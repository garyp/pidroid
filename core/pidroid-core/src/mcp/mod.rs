//! MCP servers over HTTP (plan 2e): the server store ([`config`]), what Rust knows of each
//! server while PiDroid runs ([`McpState`]), the `tools/list` and `initialize` observer
//! ([`observe`]) and the `mcp-http` built-in's host functions ([`host`]).
//!
//! **Read-only auto-allow** (Phase 4 W3 C1): every tool asks by default. A server's
//! "Allow read-only tools without asking" ([`McpState::set_read_only_auto`]) pins the digests of
//! what the server reported then; its read-only tools run without a card only while what egress
//! observes still matches. The first mismatch (a pinned tool changed, as each `tools/list` page
//! arrives; a pinned tool missing from a complete list; other instructions) turns it off on
//! disk, withdraws the broker's read-only set and files an `McpChanged` notice (F4, F6). Tool
//! annotations are untrusted unless the server is (MCP 2025-11-25 `server/tools.mdx` L213–214):
//! the user's opt-in is that trust, bound to what they saw.

pub mod config;
pub(crate) mod host;
pub mod observe;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};

use tokio::sync::watch;
use url::Url;

pub use config::{
    binding, check_token, secret_name, McpAuth, McpError, McpPins, McpServer, McpStore,
    PreparedSave, SaveEffect, CONFIG_VERSION, MAX_MCP_SERVERS,
};
pub use observe::{
    instructions_digest, parse_tools_list, tool_digest, ToolsPage, MAX_OBSERVED_BYTES,
};

use crate::broker::capability::{card_unsafe, is_identifier};
use crate::broker::Broker;
use crate::policy::{NoticeKind, PolicyStore};

/// The refusal of [`McpState::set_read_only_auto`] before the server's tools were observed.
pub const CONNECT_FIRST: &str = "Connect the server first.";
/// Most tool names an `McpChanged` notice names; the rest are counted.
const MAX_CHANGED_NAMED: usize = 3;

/// Most tools Rust keeps per server (plan 2e "Caps and values", `MAX_MCP_TOOLS`).
pub const MAX_MCP_TOOLS: usize = 256;
/// Longest reason a server is not reachable, in characters, as Settings shows it.
pub const MAX_REASON_CHARS: usize = 300;

/// `reason` (the runtime's text, untrusted) cut to [`MAX_REASON_CHARS`] characters, with
/// card-unsafe characters replaced.
pub fn shown_reason(reason: &str) -> String {
    reason
        .chars()
        .take(MAX_REASON_CHARS)
        .map(|c| if card_unsafe(c) { '\u{FFFD}' } else { c })
        .collect()
}

/// A server's connection as the running runtime last reported it (`mcp_status`): display only
/// (Settings' state line). Nothing is allowed or refused on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerStatus {
    /// `connecting`, `connected` or `failed`.
    pub state: &'static str,
    /// Why it failed ([`shown_reason`]), while `failed`.
    pub error: Option<String>,
    /// Tools the runtime left out because their names are not supported.
    pub skipped: u32,
}

/// What a status report asks of the caller ([`McpState::report`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Reported {
    /// Nothing more.
    Nothing,
    /// The first failure of an episode: file one `McpUnreachable` notice, unless one is open.
    /// The notice names only the server: the reason, the runtime's text, stays in Settings.
    Unreachable,
    /// Connected: the server's open `McpUnreachable` notices are dismissed.
    Connected,
}

/// A configured server, as egress matches requests against it (plan 2e decisions 3 and 11).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub server: String,
    /// The server's URL, normalized (no fragment: the store refuses one).
    pub url: Url,
    /// The server is on. Only an endpoint that is on is reached without a `net:` card, gets its
    /// token, and has read-only defaults; every POST to the origin of any configured server, on
    /// or off, has its JSON-RPC body checked.
    pub on: bool,
    /// "On my local network": egress may connect to a private address for this URL only.
    pub local_network: bool,
    /// "Allow read-only tools without asking" is on, pinned to [`Self::pins`].
    pub read_only_auto: bool,
    pub pins: Option<Arc<McpPins>>,
}

impl Endpoint {
    /// Server `s`'s endpoint, when its URL parses.
    pub fn of(s: &McpServer) -> Option<Self> {
        Some(Self {
            server: s.name.clone(),
            url: Url::parse(&s.url).ok()?,
            on: s.on,
            local_network: s.local_network,
            read_only_auto: s.read_only_auto,
            pins: s.pins.clone().map(Arc::new),
        })
    }
}

/// The endpoints of the servers in `servers`, on or off.
pub fn endpoints(servers: &[McpServer]) -> Vec<Endpoint> {
    servers.iter().filter_map(Endpoint::of).collect()
}

/// One tool of a server's `tools/list` answer, as Rust read it. `title` and `description` are
/// the server's text (untrusted), cut to 256 characters for display with card-unsafe characters
/// replaced; `digest` is of the tool as sent ([`observe::tool_digest`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObservedTool {
    pub name: String,
    pub title: Option<String>,
    /// Characters of the title cut for display.
    pub title_more: u32,
    pub description: Option<String>,
    /// Characters of the description cut for display.
    pub description_more: u32,
    /// [`observe::tool_digest`] of the tool, untruncated.
    pub digest: [u8; 32],
    /// The server marked it `annotations.readOnlyHint: true`.
    pub read_only: bool,
    /// The arguments its input schema mirrors into `Mcp-Param-*` headers (`x-mcp-header`);
    /// `None` when an annotation is invalid, so pi-mcp leaves the tool out.
    pub header_bindings: Option<Vec<HeaderBinding>>,
}

/// An argument a tool mirrors into header `Mcp-Param-<header>` (pi-mcp 1.8.0
/// `toolHeaderBindings`, `dist/protocol/http-headers.js`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeaderBinding {
    /// The argument's path in `arguments`, through objects only.
    pub path: Vec<String>,
    /// The header name after `Mcp-Param-`, as the schema spells it.
    pub header: String,
}

/// A server's `initialize` (or `server/discover`) answer as Rust read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handshake {
    /// Its `instructions` for display: cut at 8 KiB, card-unsafe characters but line breaks
    /// replaced; `None` when it sent none.
    pub instructions: Option<String>,
    /// Characters cut for display.
    pub instructions_more: u32,
    /// [`observe::instructions_digest`] of the instructions as sent; `None` when it sent none.
    pub digest: Option<[u8; 32]>,
}

impl Handshake {
    fn of(instructions: Option<String>) -> Self {
        let digest = instructions.as_deref().map(instructions_digest);
        let shown = instructions
            .as_deref()
            .map(|t| observe::shown_bytes(t, observe::MAX_INSTRUCTIONS_BYTES));
        Self {
            instructions_more: shown.as_ref().map_or(0, |s| s.1),
            instructions: shown.map(|s| s.0),
            digest,
        }
    }
}

#[derive(Debug, Default, Clone)]
struct Observed {
    tools: Vec<ObservedTool>,
    /// Tools left out because their names break the capability identifier rule.
    skipped: u32,
    /// A paged list is under way: the last page had a `nextCursor`, so the next adds to it.
    listing: bool,
    /// A page was read since the list was last cleared.
    listed: bool,
    /// The last handshake read; `None` before one, or after one could not be read.
    handshake: Option<Handshake>,
}

impl Observed {
    /// Drops the tools (they all ask until the next list is read); keeps the handshake.
    fn clear_tools(&mut self) {
        self.tools.clear();
        self.skipped = 0;
        self.listing = false;
        self.listed = false;
    }
}

/// Where a dropped auto-allow is written and noticed: the data directory's config directory and
/// the running agent's policy store ([`McpState::attach_broker`]).
#[derive(Default)]
struct Sink {
    config_dir: Option<PathBuf>,
    policy: Weak<PolicyStore>,
}

/// What Rust knows of the configured servers while the process runs, one per
/// [`crate::app::App`] (shared with each agent it starts, through
/// [`crate::agent::AgentConfig::mcp`], and so with egress): every configured server's
/// endpoint, and the tools egress observed in each server's `tools/list` answers.
///
/// The read-only tools of a server that is on and does not ask before every tool are the
/// broker's read-only defaults ([`Broker::set_mcp_read_only`]): set from what egress saw, never
/// from JS (Review Focus 2).
///
/// Everything is behind one lock, broker updates included, so a check and the write it allows
/// cannot be split by a concurrent change. Each server has a **generation**, bumped by
/// [`Self::forget`] and by a [`Self::replace_endpoints`] that changes the server: an observed
/// `tools/list` answer is recorded only under the generation its request was sent in, so an
/// answer from a server's old URL never lands on its new one.
pub struct McpState {
    inner: Mutex<Inner>,
    /// Bumped on every status change, running or not, and endpoint change: Settings' state
    /// lines follow it ([`crate::app::App`]).
    changes: watch::Sender<u64>,
}

impl Default for McpState {
    fn default() -> Self {
        Self {
            inner: Mutex::default(),
            changes: watch::Sender::new(0),
        }
    }
}

#[derive(Default)]
struct Inner {
    endpoints: Vec<Endpoint>,
    observed: HashMap<String, Observed>,
    generations: HashMap<String, u64>,
    /// The running agent's broker; weak, so a stopped agent's broker (and its data directory
    /// lock) is not kept alive by the app.
    broker: Weak<Broker>,
    /// An agent is running ([`McpState::attach_broker`] until [`McpState::detach_broker`]).
    running: bool,
    /// Each server's last status from the current runtime.
    status: HashMap<String, ServerStatus>,
    /// Servers in a failure episode: one that failed since it last connected, since the runtime
    /// started, or since its configuration changed. Its notice was filed (or one was open).
    failing: HashSet<String>,
    /// Each server's tools that run without asking now (what [`Inner::apply`] last set).
    auto: HashMap<String, Vec<String>>,
    sink: Sink,
}

impl Inner {
    fn generation(&self, server: &str) -> u64 {
        self.generations.get(server).copied().unwrap_or(0)
    }

    /// A new generation: answers in flight are not recorded. A paged list under way starts
    /// again with the next page read.
    fn bump(&mut self, server: &str) {
        let g = self.generations.entry(server.to_owned()).or_insert(0);
        *g = g.wrapping_add(1);
        if let Some(o) = self.observed.get_mut(server) {
            o.listing = false;
        }
    }

    /// Checks `server`'s pins against what was observed, then sets the broker's read-only
    /// defaults of `server`. `changed` names tools a page just read showed changed.
    ///
    /// When "Allow read-only tools without asking" is on and anything observed differs from
    /// its pins (a pinned tool's digest, as in `changed` or among the tools kept; a pinned tool
    /// missing from a complete list; the instructions' digest) it is turned off ([`Self::drop_auto`]).
    /// Then the defaults are the tools the server marks read-only whose digests equal their
    /// pins, when the server is on, its handshake was read and its instructions match; none
    /// otherwise. A tool with no pin (new since the opt-in) asks.
    fn apply(&mut self, server: &str, mut changed: Vec<String>) {
        let endpoint = self.endpoints.iter().find(|e| e.server == server).cloned();
        let pins = endpoint
            .as_ref()
            .filter(|e| e.read_only_auto)
            .and_then(|e| e.pins.clone());
        let observed = self.observed.get(server);
        if let (Some(pins), Some(o)) = (&pins, observed) {
            for t in &o.tools {
                if pins.tools.get(&t.name).is_some_and(|d| *d != t.digest) {
                    changed.push(t.name.clone());
                }
            }
            if o.listed && !o.listing {
                for name in pins.tools.keys() {
                    if !o.tools.iter().any(|t| &t.name == name) {
                        changed.push(name.clone());
                    }
                }
            }
            let instructions = o
                .handshake
                .as_ref()
                .is_some_and(|h| h.digest != pins.instructions);
            changed.retain(|c| pins.tools.contains_key(c));
            if !changed.is_empty() || instructions {
                self.drop_auto(server, changed, instructions);
                return self.apply(server, Vec::new());
            }
        }
        let auto: Vec<String> = match (&pins, observed, &endpoint) {
            (Some(pins), Some(o), Some(e))
                if e.on
                    && o
                        .handshake
                        .as_ref()
                        .is_some_and(|h| h.digest == pins.instructions) =>
            {
                o.tools
                    .iter()
                    .filter(|t| t.read_only && pins.tools.get(&t.name) == Some(&t.digest))
                    .map(|t| t.name.clone())
                    .collect()
            }
            _ => Vec::new(),
        };
        if let Some(broker) = self.broker.upgrade() {
            if auto.is_empty() {
                broker.forget_mcp(server);
            } else {
                broker.set_mcp_read_only(server, auto.clone());
            }
        }
        if auto.is_empty() {
            self.auto.remove(server);
        } else {
            self.auto.insert(server.to_owned(), auto);
        }
    }

    /// Turns `server`'s read-only auto-allow off: in memory at once, then in `mcp.json`
    /// (atomically), and files an `McpChanged` notice naming `changed` (pinned tool names) or
    /// its instructions, replacing an open one for the server. A failed write or notice is
    /// logged: the auto-allow is off in memory either way, and a store that still holds the
    /// pins is checked again when the endpoints are next replaced.
    fn drop_auto(&mut self, server: &str, mut changed: Vec<String>, instructions: bool) {
        if let Some(e) = self.endpoints.iter_mut().find(|e| e.server == server) {
            e.read_only_auto = false;
            e.pins = None;
        }
        if let Some(dir) = &self.sink.config_dir {
            let written = McpStore::open(dir).and_then(|mut store| {
                if store.get(server).is_some_and(|s| s.read_only_auto) {
                    store.set_read_only_auto(server, None)?;
                }
                Ok(())
            });
            if let Err(e) = written {
                log::warn!(target: "pidroid::mcp", "{server}: could not turn read-only auto-allow off: {e}");
            }
        }
        let mut seen = HashSet::new();
        changed.retain(|c| seen.insert(c.clone()));
        let text = changed_text(&changed, instructions);
        if let Some(policy) = self.sink.policy.upgrade() {
            let filed = policy.notices().and_then(|open| {
                for n in open {
                    if n.kind == NoticeKind::McpChanged && n.detail["server"] == server {
                        policy.dismiss_notice(n.id)?;
                    }
                }
                policy.add_notice(
                    NoticeKind::McpChanged,
                    serde_json::json!({ "server": server, "changed": text }),
                )
            });
            if let Err(e) = filed {
                log::warn!(target: "pidroid::mcp", "{server}: could not file the McpChanged notice: {e}");
            }
        }
    }

    fn apply_all(&mut self) {
        let mut servers: Vec<String> = self.observed.keys().cloned().collect();
        servers.extend(self.endpoints.iter().map(|e| e.server.clone()));
        servers.sort();
        servers.dedup();
        for s in servers {
            self.apply(&s, Vec::new());
        }
    }
}

/// The `changed` text of an `McpChanged` notice: up to [`MAX_CHANGED_NAMED`] tool names, a
/// count of the rest, and `its instructions`.
fn changed_text(tools: &[String], instructions: bool) -> String {
    let mut parts: Vec<String> = tools.iter().take(MAX_CHANGED_NAMED).cloned().collect();
    if tools.len() > MAX_CHANGED_NAMED {
        parts.push(format!("{} more tools", tools.len() - MAX_CHANGED_NAMED));
    }
    if instructions {
        parts.push("its instructions".into());
    }
    match parts.as_slice() {
        [] => "its tools".into(),
        [one] => one.clone(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

impl std::fmt::Debug for McpState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpState")
            .field("endpoints", &self.lock().endpoints)
            .finish_non_exhaustive()
    }
}

impl McpState {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn changed(&self) {
        self.changes.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// Makes `broker` (a starting agent's) the one whose read-only defaults follow this state,
    /// and gives it the read-only tools observed so far. An agent runs from now on. A dropped
    /// auto-allow is written to `config_dir`'s `mcp.json` and noticed in `policy`.
    pub fn attach_broker(&self, broker: &Arc<Broker>, config_dir: &Path, policy: &Arc<PolicyStore>) {
        let mut inner = self.lock();
        inner.broker = Arc::downgrade(broker);
        inner.sink = Sink {
            config_dir: Some(config_dir.to_owned()),
            policy: Arc::downgrade(policy),
        };
        inner.running = true;
        inner.apply_all();
        drop(inner);
        self.changed();
    }

    /// The agent of `broker` stopped: no agent runs, and no status is known. Does nothing when
    /// another agent's broker is attached.
    pub fn detach_broker(&self, broker: &Arc<Broker>) {
        let mut inner = self.lock();
        if !std::ptr::eq(inner.broker.as_ptr(), Arc::as_ptr(broker)) {
            return;
        }
        inner.broker = Weak::new();
        inner.running = false;
        inner.status.clear();
        inner.failing.clear();
        drop(inner);
        self.changed();
    }

    /// A new runtime starts: the old one's statuses and failure episodes end.
    pub(crate) fn runtime_started(&self) {
        let mut inner = self.lock();
        inner.status.clear();
        inner.failing.clear();
        // The new runtime lists every server from its first page.
        for o in inner.observed.values_mut() {
            o.listing = false;
        }
        drop(inner);
        self.changed();
    }

    /// Whether an agent runs.
    pub fn running(&self) -> bool {
        self.lock().running
    }

    /// Server `server`'s last status from the running runtime, if any.
    pub fn status(&self, server: &str) -> Option<ServerStatus> {
        self.lock().status.get(server).cloned()
    }

    /// Bumped on every status or endpoint change, and on every recorded `tools/list` page.
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    /// Records the runtime's status of `server`, a configured server that is on (else `None`):
    /// connected ends its failure episode; the first failure of an episode asks for a notice.
    pub(crate) fn report(&self, server: &str, status: ServerStatus) -> Option<Reported> {
        let mut inner = self.lock();
        if !inner.endpoints.iter().any(|e| e.server == server && e.on) {
            return None;
        }
        let out = match status.state {
            "connected" => {
                inner.failing.remove(server);
                Reported::Connected
            }
            "failed" if inner.failing.insert(server.to_owned()) => Reported::Unreachable,
            _ => Reported::Nothing,
        };
        inner.status.insert(server.to_owned(), status);
        drop(inner);
        self.changed();
        Some(out)
    }

    /// Replaces the configured servers' endpoints. A server whose endpoint changed (URL, on,
    /// local network, read-only auto-allow or pins) or went gets a new generation; then every
    /// server's pins are checked and its read-only defaults re-applied: one turned off, or with
    /// auto-allow off, has none.
    ///
    /// A server whose URL changed, or that went, also loses what was observed of it (final
    /// review M2: the old URL's read-only marks never apply to the new one). Only a change of
    /// URL or of on/off, or a server that went, ends its status and failure episode: the
    /// runtime reports it again (final review I1). Toggling read-only auto-allow or "On my
    /// local network" keeps them.
    pub fn replace_endpoints(&self, endpoints: Vec<Endpoint>) {
        let mut inner = self.lock();
        let mut changed: Vec<String> = Vec::new();
        let mut restarted: Vec<String> = Vec::new();
        let mut moved: Vec<String> = Vec::new();
        for old in &inner.endpoints {
            let new = endpoints.iter().find(|e| e.server == old.server);
            if new != Some(old) {
                changed.push(old.server.clone());
            }
            if new.is_none_or(|n| n.url != old.url) {
                moved.push(old.server.clone());
            }
            if new.is_none_or(|n| n.url != old.url || n.on != old.on) {
                restarted.push(old.server.clone());
            }
        }
        for new in &endpoints {
            if !inner.endpoints.iter().any(|e| e.server == new.server) {
                changed.push(new.server.clone());
                restarted.push(new.server.clone());
            }
        }
        for s in &changed {
            inner.bump(s);
        }
        for s in &moved {
            inner.observed.remove(s);
        }
        for s in &restarted {
            // The runtime reports the server again.
            inner.status.remove(s);
            inner.failing.remove(s);
        }
        inner.endpoints = endpoints;
        inner.apply_all();
        drop(inner);
        self.changed();
    }

    /// The endpoint, of a server that is on, whose URL is exactly `url` (normalized, with its
    /// query; the fragment is ignored).
    pub fn endpoint_for(&self, url: &Url) -> Option<Endpoint> {
        let url = without_fragment(url);
        self.lock()
            .endpoints
            .iter()
            .find(|e| e.on && e.url == url)
            .cloned()
    }

    /// [`Self::endpoint_for`] and that server's generation, read under one lock, so an
    /// observation captured with them can never pair an old URL with a newer generation (fix
    /// round 2, I2).
    pub fn endpoint_and_generation(&self, url: &Url) -> Option<(Endpoint, u64)> {
        let url = without_fragment(url);
        let inner = self.lock();
        let e = inner.endpoints.iter().find(|e| e.on && e.url == url)?;
        Some((e.clone(), inner.generation(&e.server)))
    }

    /// The endpoints of every configured server, on or off, whose URL has `url`'s origin.
    pub fn on_origin(&self, url: &Url) -> Vec<Endpoint> {
        let origin = url.origin();
        self.lock()
            .endpoints
            .iter()
            .filter(|e| e.url.origin() == origin)
            .cloned()
            .collect()
    }

    /// Server `server`'s current generation (see the type's docs).
    pub fn generation(&self, server: &str) -> u64 {
        self.lock().generation(server)
    }

    /// The tools of `server` that run without asking now.
    pub fn auto_allowed(&self, server: &str) -> Vec<String> {
        self.lock().auto.get(server).cloned().unwrap_or_default()
    }

    /// `server`'s last handshake read, if any.
    pub fn handshake(&self, server: &str) -> Option<Handshake> {
        self.lock().observed.get(server)?.handshake.clone()
    }

    /// `server`'s read-only auto-allow, set by trusted UI only ([`crate::app::App`]): `true`
    /// pins the digests of the tools and instructions observed now (refused with
    /// [`CONNECT_FIRST`] before a tool list and a handshake were read), `false` clears them.
    /// Written to `config_dir`'s `mcp.json`, then the endpoints are replaced, which checks the
    /// pins against what was observed meanwhile.
    pub fn set_read_only_auto(
        &self,
        config_dir: &Path,
        server: &str,
        on: bool,
    ) -> Result<(), McpError> {
        let mut store = McpStore::open(config_dir)?;
        if store.get(server).is_none() {
            let shown = config::shown(server);
            return Err(McpError::Invalid(format!("No server is named {shown}")));
        }
        let pins = if on {
            let inner = self.lock();
            let o = inner
                .observed
                .get(server)
                .filter(|o| o.listed)
                .ok_or_else(|| McpError::Invalid(CONNECT_FIRST.into()))?;
            let h = o
                .handshake
                .as_ref()
                .ok_or_else(|| McpError::Invalid(CONNECT_FIRST.into()))?;
            Some(McpPins {
                tools: o.tools.iter().map(|t| (t.name.clone(), t.digest)).collect(),
                instructions: h.digest,
            })
        } else {
            None
        };
        store.set_read_only_auto(server, pins)?;
        self.replace_endpoints(endpoints(&store.servers()));
        Ok(())
    }

    /// The tools observed for `server` and how many were skipped for their names.
    pub fn observed(&self, server: &str) -> (Vec<ObservedTool>, u32) {
        self.lock()
            .observed
            .get(server)
            .map(|o| (o.tools.clone(), o.skipped))
            .unwrap_or_default()
    }

    /// The `Mcp-Param-*` bindings of tool `tool` of `server`, as observed: `None` when the tool
    /// was not observed, `Some(None)` when its annotations are invalid.
    pub fn header_bindings(&self, server: &str, tool: &str) -> Option<Option<Vec<HeaderBinding>>> {
        self.lock()
            .observed
            .get(server)?
            .tools
            .iter()
            .find(|t| t.name == tool)
            .map(|t| t.header_bindings.clone())
    }

    /// Forgets what was observed of `server`, and the broker its read-only set, so a server
    /// saved later under the same name inherits nothing (decision 12). Answers in flight are
    /// not recorded (a new generation).
    pub fn forget(&self, server: &str) {
        let mut inner = self.lock();
        inner.bump(server);
        inner.observed.remove(server);
        inner.auto.remove(server);
        inner.status.remove(server);
        inner.failing.remove(server);
        if let Some(broker) = inner.broker.upgrade() {
            broker.forget_mcp(server);
        }
        drop(inner);
        self.changed();
    }

    /// Records one page of `server`'s `tools/list` answer under its current generation
    /// ([`Self::record_page_at`]), as the last page of its list.
    pub fn record_page(&self, server: &str, tools: Vec<ObservedTool>) {
        let generation = self.generation(server);
        self.record_page_at(
            server,
            generation,
            Some(ToolsPage { tools, more: false }),
        );
    }

    /// Records one page of `server`'s `tools/list` answer, as egress read it, whatever request
    /// JS sent (F4). A page read after the last page of a list starts a new list; one read
    /// while a list is under way (the last page had a `nextCursor`) adds to it. A tool whose
    /// name breaks the capability identifier rule is left out and counted as skipped; tools
    /// past [`MAX_MCP_TOOLS`] are left out; a name seen already in this list takes the later
    /// tool. Each tool is checked against its pin as its page arrives, and a list's last page
    /// also checks that no pinned tool went ([`Inner::apply`]).
    ///
    /// `page` `None` (an answer that could not be read: too large, malformed, an error, or
    /// one JS dropped before its response) clears the server's tools, so they all ask. So does
    /// a page of another `generation` (the server changed since the request was sent): it is
    /// not recorded, and returns `false`, but what JS read of it is not what Rust holds.
    /// Watchers of [`Self::changes`] are told: the runtime can report the server connected
    /// before egress reaches the answer's end, and Settings must not keep the tool count of
    /// that report.
    pub fn record_page_at(&self, server: &str, generation: u64, page: Option<ToolsPage>) -> bool {
        let mut inner = self.lock();
        let current = inner.generation(server) == generation;
        let mut changed = Vec::new();
        match page.filter(|_| current) {
            None => {
                if let Some(o) = inner.observed.get_mut(server) {
                    o.clear_tools();
                }
            }
            Some(page) => {
                let pins = inner
                    .endpoints
                    .iter()
                    .find(|e| e.server == server && e.read_only_auto)
                    .and_then(|e| e.pins.clone());
                let entry = inner.observed.entry(server.to_owned()).or_default();
                if !entry.listing {
                    entry.clear_tools();
                }
                entry.listed = true;
                entry.listing = page.more;
                for tool in page.tools {
                    if !is_identifier(&tool.name) {
                        entry.skipped = entry.skipped.saturating_add(1);
                        continue;
                    }
                    if pins
                        .as_ref()
                        .and_then(|p| p.tools.get(&tool.name))
                        .is_some_and(|d| *d != tool.digest)
                    {
                        changed.push(tool.name.clone());
                    }
                    if let Some(t) = entry.tools.iter_mut().find(|t| t.name == tool.name) {
                        *t = tool;
                    } else if entry.tools.len() < MAX_MCP_TOOLS {
                        entry.tools.push(tool);
                    }
                }
            }
        }
        inner.apply(server, changed);
        drop(inner);
        self.changed();
        current
    }

    /// Records `server`'s handshake (`initialize`, or `server/discover`) as egress read it:
    /// `Some(instructions)` (`None` inside: it sent none), or `None` when the answer could not
    /// be read, which leaves its instructions unknown, so no tool runs without asking until the
    /// next is read. Another `generation`'s answer is not recorded and also leaves them unknown
    /// (returns `false`). Then the pins are checked ([`Inner::apply`]).
    pub fn record_handshake_at(
        &self,
        server: &str,
        generation: u64,
        instructions: Option<Option<String>>,
    ) -> bool {
        let mut inner = self.lock();
        let current = inner.generation(server) == generation;
        match instructions.filter(|_| current) {
            Some(i) => {
                inner.observed.entry(server.to_owned()).or_default().handshake =
                    Some(Handshake::of(i));
            }
            None => {
                if let Some(o) = inner.observed.get_mut(server) {
                    o.handshake = None;
                }
            }
        }
        inner.apply(server, Vec::new());
        drop(inner);
        self.changed();
        current
    }
}

/// `url` without its fragment.
pub(crate) fn without_fragment(url: &Url) -> Url {
    let mut url = url.clone();
    url.set_fragment(None);
    url
}

#[cfg(test)]
mod reason_tests {
    use super::*;

    /// The runtime's reason is cut at 300 characters and cleaned of card-unsafe characters.
    #[test]
    fn shown_reason_cut_and_cleaned() {
        let long = format!("a\u{202e}b{}", "x".repeat(400));
        let shown = shown_reason(&long);
        assert_eq!(shown.chars().count(), MAX_REASON_CHARS);
        assert!(shown.starts_with("a\u{FFFD}b"), "{shown}");
    }
}
