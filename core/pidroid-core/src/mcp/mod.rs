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
//!
//! **Answers delivered elsewhere** (Task 4 fix round 1, C2). pi-mcp takes a response from any
//! stream of the server (`client.js` L572-589 matches it to whichever request is pending), so
//! a server could answer a `tools/list` on another body (an `initialize` stream it holds open)
//! while the request's own body shows Rust something else. So egress watches every answer body
//! of an endpoint ([`crate::egress`]'s body watcher), and:
//! - From the moment an observed request is classified ([`Pending`]) until its own body
//!   yields its response, nothing of its server runs without asking. Every other end (an
//!   error, a status that is not 2xx, a redirect, a body dropped or without the response)
//!   records it unreadable.
//! - A response with its id seen on any other body of the server, before or after, makes that
//!   answer unreadable, or, once recorded, what it recorded unknown ([`McpState::seen_response`]).
//! - A response whose id names no request Rust classified for the server's current client
//!   (fix round 2) taints the server: a well-behaved server never sends one, and pi-mcp may have
//!   taken it for a request it never sent (`authorizedFetch` checks the abort signal after
//!   `pending.set`, before the POST), so Rust never saw it. Each client starts with
//!   `initialize` (`client.js` L224-226; the runtime sets no `protocol`, so it never starts
//!   with `server/discover`), which starts the list of its ids ([`McpState::sent_request`]).
//! - A body Rust cannot follow as JS does (an event it cannot decode or parse, an SSE event
//!   over the cap) makes all of the server's observations unknown, and while it stays open
//!   nothing of the server runs without asking.
//!
//! **Writes of `mcp.json`** (fix round 1, M1 and M2): every read-modify-write holds one lock
//! ([`McpState::lock_store`]). A dropped auto-allow is written, and its notice filed, after
//! the state's own lock is released, and only while the stored pins are still the ones dropped.

pub mod config;
pub(crate) mod host;
pub mod oauth;
pub mod observe;

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use serde_json::Value;
use tokio::sync::watch;
use url::Url;

pub use config::{
    binding, check_token, secret_name, AnytypeTier, McpAuth, McpError, McpPins, McpServer,
    McpStore, PreparedSave, SaveEffect, ANYTYPE_DEFAULT_PACKAGE, ANYTYPE_DESCRIPTION,
    CONFIG_VERSION, MAX_MCP_SERVERS,
};
pub use observe::{
    instructions_digest, parse_tools_list, tool_digest, RpcId, ToolsPage, MAX_OBSERVED_BYTES,
};

use self::oauth::rules::Challenge;
use crate::broker::capability::{card_unsafe, is_identifier};
use crate::broker::Broker;
use crate::policy::{NoticeKind, PolicyStore};

/// What an observed answer is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Observe {
    /// A `tools/list` page.
    Tools,
    /// An `initialize` or `server/discover` answer, for its `instructions`.
    Handshake,
}

/// Most response ids remembered per server from bodies still open ([`Watch::seen`]).
const MAX_SEEN: usize = 256;

/// Most request ids remembered per server for its current client ([`Watch::sent`]): a response
/// to an older one taints the server.
const MAX_SENT: usize = 4096;

/// The refusal of [`McpState::set_read_only_auto`] before the server's tools were observed.
pub const CONNECT_FIRST: &str = "Connect the server first.";
/// The refusal of [`McpState::set_read_only_auto`] when what Rust observed of the server differs
/// from what the server page showed (final review m1).
pub const TOOLS_CHANGED: &str = "The server's tools changed; look again.";
/// Most tool names an `McpChanged` notice names; the rest are counted.
const MAX_CHANGED_NAMED: usize = 3;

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

/// Why an `auth: null` server on plain http that answered 401 `Bearer` failed to connect
/// (final review M2): sign-in needs https, so it is not marked as needing one.
pub const PLAIN_HTTP_SIGN_IN: &str =
    "The server asks for a token or a sign-in. Sign-in needs an https address: choose Token and enter one.";

/// A server's connection as the running runtime last reported it (`mcp_status`): display only
/// (Settings' state line). Nothing is allowed or refused on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerStatus {
    /// `connecting`, `connected` or `failed`.
    pub state: &'static str,
    /// Why it failed ([`shown_reason`]), while `failed`.
    pub error: Option<String>,
    /// Tools the runtime left out because their names or input schemas are not supported.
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

/// A 401, or a 403 `insufficient_scope`, that egress read on a server's endpoint hop (Phase 5
/// design "Finding out that a server needs sign-in"): the hop's own head, before any redirect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedChallenge {
    pub status: u16,
    /// Its `WWW-Authenticate`, parsed as pi-mcp does ([`oauth::rules::parse_www_authenticate`]).
    pub challenge: Challenge,
    /// The SHA-256 of the token egress substituted for `mcp-<server>` on that hop, if any.
    pub token_hash: Option<[u8; 32]>,
    /// The server's generation the request was sent under.
    pub generation: u64,
    /// When egress read it, in ms since the Unix epoch.
    pub at_ms: i64,
}

/// Why a server needs the user to sign in (P6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpNeed {
    /// It needs a sign-in it never had.
    SignIn,
    /// Its sign-in can no longer be used or renewed.
    SignInAgain,
    /// It asked for more access than the sign-in has (a 403 `insufficient_scope`).
    MoreAccess,
}

impl McpNeed {
    /// `sign-in`, `sign-in-again` or `more-access`: Settings' `sign_in_need` and the notice's.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SignIn => "sign-in",
            Self::SignInAgain => "sign-in-again",
            Self::MoreAccess => "more-access",
        }
    }
}

impl std::fmt::Display for McpNeed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A server's sign-in state, written only by Rust (egress, a sign-in, a renewal).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpAuthState {
    SignedIn,
    NeedsSignIn(McpNeed),
}

/// What kind of authentication a configured server has, as egress's 401 rule reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AuthKind {
    None,
    Token,
    OAuth,
    Anytype,
}

impl AuthKind {
    fn of(s: &McpServer) -> Self {
        match &s.auth {
            None => Self::None,
            Some(McpAuth::Token { .. }) => Self::Token,
            Some(McpAuth::OAuth { .. }) => Self::OAuth,
            Some(McpAuth::Anytype { .. }) => Self::Anytype,
        }
    }
}

/// Files server `server`'s `McpSignInNeeded` notice `{server, need}` in `policy`, unless one is
/// open for it. The caller holds [`McpState::sign_in_notices`].
fn file_sign_in_notice(
    policy: &PolicyStore,
    server: &str,
    need: McpNeed,
) -> Result<(), crate::policy::PolicyError> {
    let open = policy
        .notices()?
        .into_iter()
        .any(|n| n.kind == NoticeKind::McpSignInNeeded && n.detail["server"] == server);
    if !open {
        policy.add_notice(
            NoticeKind::McpSignInNeeded,
            serde_json::json!({ "server": server, "need": need.as_str() }),
        )?;
    }
    Ok(())
}

/// Dismisses server `server`'s open `McpSignInNeeded` notices (it signed in).
fn dismiss_sign_in_notices(
    policy: &PolicyStore,
    server: &str,
) -> Result<(), crate::policy::PolicyError> {
    for n in policy.notices()? {
        if n.kind == NoticeKind::McpSignInNeeded && n.detail["server"] == server {
            policy.dismiss_notice(n.id)?;
        }
    }
    Ok(())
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
    /// What the endpoint is: a configured URL, or the Anytype link's live endpoint.
    pub kind: EndpointKind,
}

/// What an [`Endpoint`] is (Anytype phase, `DESIGN` "Egress: exactly one loopback URL").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndpointKind {
    /// A server the user configured by URL.
    Http,
    /// The Anytype link's endpoint while it is `Ready`: egress connects to exactly `addr`, and
    /// refuses everything else on its origin.
    Anytype { addr: SocketAddr },
}

impl Endpoint {
    /// Server `s`'s endpoint, when it has a URL that parses (an Anytype server has none until
    /// its link makes one).
    pub fn of(s: &McpServer) -> Option<Self> {
        Some(Self {
            server: s.name.clone(),
            url: Url::parse(s.url.as_deref()?).ok()?,
            on: s.on,
            local_network: s.local_network,
            read_only_auto: s.read_only_auto,
            pins: s.pins.clone().map(Arc::new),
            kind: EndpointKind::Http,
        })
    }

    /// An `Http` endpoint that would reach the live Anytype socket `anytype` ([`reaches_socket`];
    /// a coincidence of ephemeral ports): treated as off while Anytype is `Ready` (`DESIGN`
    /// "Collisions").
    fn collides_with(&self, anytype: SocketAddr) -> bool {
        self.kind == EndpointKind::Http && reaches_socket(&self.url, None, anytype)
    }
}

/// Whether a connection for `url`, pinned to `pin`, would reach the loopback socket `addr`
/// (Anytype's): its port is `addr`'s and its host (or pin) is `addr`'s IP, any loopback or
/// unspecified address (`0.0.0.0` and `::` connect to the local host), an IPv4-mapped form of
/// one, or `localhost` (and `*.localhost`). Any scheme.
pub fn reaches_socket(url: &Url, pin: Option<IpAddr>, addr: SocketAddr) -> bool {
    if url.port_or_known_default() != Some(addr.port()) {
        return false;
    }
    let local = |ip: IpAddr| {
        let ip = ip.to_canonical();
        ip == addr.ip().to_canonical() || ip.is_loopback() || ip.is_unspecified()
    };
    if pin.is_some_and(local) {
        return true;
    }
    match url.host() {
        Some(url::Host::Ipv4(ip)) => local(IpAddr::V4(ip)),
        Some(url::Host::Ipv6(ip)) => local(IpAddr::V6(ip)),
        Some(url::Host::Domain(d)) => {
            let d = d.trim_end_matches('.').to_ascii_lowercase();
            d == "localhost" || d.ends_with(".localhost")
        }
        None => false,
    }
}

/// The row error of a server whose address the live Anytype endpoint holds (Copy, Collision).
pub const ANYTYPE_COLLISION: &str = "This address is in use by Anytype.";

/// The endpoints of the servers in `servers`, on or off. An Anytype server has none here: its
/// endpoint is the link's ([`McpState::set_anytype`]).
pub fn endpoints(servers: &[McpServer]) -> Vec<Endpoint> {
    servers.iter().filter_map(Endpoint::of).collect()
}

/// The URL of the Anytype endpoint at `addr` for `tier`: `http://127.0.0.1:<port>/mcp/<tier>`.
pub fn anytype_url(addr: SocketAddr, tier: AnytypeTier) -> String {
    format!("http://127.0.0.1:{}{}", addr.port(), tier.path())
}

/// What the store says of an Anytype server, for the endpoint its link installs.
#[derive(Debug, Clone, PartialEq, Eq)]
struct AnytypeFlags {
    on: bool,
    read_only_auto: bool,
    pins: Option<Arc<McpPins>>,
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
#[derive(Default, Clone)]
struct Sink {
    config_dir: Option<PathBuf>,
    policy: Weak<PolicyStore>,
}

/// An auto-allow [`Inner::apply`] turned off in memory, to be written and noticed once the
/// state's lock is released ([`McpState::flush`]).
struct Dropped {
    server: String,
    /// The pins dropped: the store is changed only while it still holds them.
    pins: Arc<McpPins>,
    changed: Vec<String>,
    instructions: bool,
}

/// What egress watches of one server's answers (see the module docs, "Answers delivered
/// elsewhere").
#[derive(Default)]
struct Watch {
    /// Observed requests whose own answer is not yet recorded.
    pending: Vec<PendingObserve>,
    /// Bodies Rust cannot follow, while they are open.
    blind: HashSet<u64>,
    /// Response ids seen in bodies still open, with the body: a request classified later with
    /// one of them starts conflicted (JS may read such a body after it sent the request).
    seen: Vec<(Value, u64)>,
    /// The ids of the answers recorded now, with what they recorded and the body each came in.
    in_force: Vec<(RpcId, Observe, u64)>,
    /// The ids of the requests Rust classified for the server's current client, newest last.
    sent: std::collections::VecDeque<RpcId>,
}

impl Watch {
    fn sent(&mut self, id: RpcId) {
        if self.sent.len() >= MAX_SENT {
            self.sent.pop_front();
        }
        self.sent.push_back(id);
    }
}

struct PendingObserve {
    token: u64,
    id: Option<RpcId>,
    /// A response with its id was seen elsewhere, or Rust lost track of a body: unreadable.
    conflicted: bool,
}

impl Watch {
    fn blocks(&self) -> bool {
        !self.pending.is_empty() || !self.blind.is_empty()
    }
}

/// Test-only: a hook [`McpState::debug_after_bump_auth`] runs after each sign-in bump, with
/// the server's name.
#[cfg(feature = "test-hooks")]
pub type BumpHook = Arc<dyn Fn(&str) + Send + Sync>;

/// What tells the running runtime that the servers it may list changed (`mcpChanged`,
/// [`McpState::set_nudge`]).
pub type NudgeHook = Arc<dyn Fn() + Send + Sync>;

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
    /// Held across every read-modify-write of `mcp.json` (M1; [`Self::lock_store`]). Taken
    /// before [`Self::inner`] when both are held, never after.
    store: Mutex<()>,
    /// Bumped on every status change, running or not, and endpoint change: Settings' state
    /// lines follow it ([`crate::app::App`]).
    changes: watch::Sender<u64>,
    /// Held across each `McpSignInNeeded` notice's check and add, and its dismissal, so two
    /// changes into `NeedsSignIn` never both file one (review M3). Taken with no other lock of
    /// this state held.
    sign_in_notices: Mutex<()>,
    /// Tells the running runtime to read `mcp_config` again ([`Self::set_nudge`]).
    nudge: Mutex<Option<NudgeHook>>,
    /// Test-only: runs after [`Self::bump_auth`] has bumped and set the state.
    #[cfg(feature = "test-hooks")]
    after_bump_auth: Mutex<Option<BumpHook>>,
}

impl Default for McpState {
    fn default() -> Self {
        Self {
            inner: Mutex::default(),
            store: Mutex::default(),
            changes: watch::Sender::new(0),
            sign_in_notices: Mutex::default(),
            nudge: Mutex::default(),
            #[cfg(feature = "test-hooks")]
            after_bump_auth: Mutex::default(),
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
    /// Auto-allows dropped under the lock, written by [`McpState::flush`] after it.
    dropped: Vec<Dropped>,
    watch: HashMap<String, Watch>,
    /// The last body token given out ([`McpState::body_token`]).
    tokens: u64,
    /// The Anytype server's endpoint while its link is `Ready`: server, address and tier.
    anytype: Option<(String, SocketAddr, AnytypeTier)>,
    /// The store's flags of each Anytype server ([`McpState::replace_servers`]).
    anytype_flags: HashMap<String, AnytypeFlags>,
    /// Each configured server's kind of authentication ([`McpState::replace_servers`]).
    auth_kinds: HashMap<String, AuthKind>,
    /// Each server's last challenge egress recorded under its current generation.
    challenges: HashMap<String, RecordedChallenge>,
    /// Each server's sign-in state under its current generation.
    auth_states: HashMap<String, McpAuthState>,
    /// Each server's last access token a forced renewal stored under its current generation, as
    /// a SHA-256 ([`McpState::forced`], Task 11).
    forced: HashMap<String, [u8; 32]>,
}

impl Inner {
    /// `base` without any Anytype server, plus the Anytype endpoint while one is installed
    /// for a configured Anytype server.
    /// An `Http` endpoint that would reach the live Anytype socket is turned off ([`Endpoint::collides_with`]).
    fn with_anytype(&self, mut base: Vec<Endpoint>) -> Vec<Endpoint> {
        base.retain(|e| !self.anytype_flags.contains_key(&e.server));
        if let Some((server, addr, tier)) = &self.anytype {
            base.retain(|e| &e.server != server);
            if let Some(f) = self.anytype_flags.get(server) {
                if let Ok(url) = Url::parse(&anytype_url(*addr, *tier)) {
                    for e in &mut base {
                        if e.collides_with(*addr) {
                            e.on = false;
                        }
                    }
                    base.push(Endpoint {
                        server: server.clone(),
                        url,
                        on: f.on,
                        local_network: false,
                        read_only_auto: f.read_only_auto,
                        pins: f.pins.clone(),
                        kind: EndpointKind::Anytype { addr: *addr },
                    });
                }
            }
        }
        base
    }

    /// The live Anytype endpoint, if one is installed.
    fn anytype_endpoint(&self) -> Option<&Endpoint> {
        self.endpoints
            .iter()
            .find(|e| matches!(e.kind, EndpointKind::Anytype { .. }))
    }

    fn generation(&self, server: &str) -> u64 {
        self.generations.get(server).copied().unwrap_or(0)
    }

    /// Sets `server`'s sign-in state. Returns the need of a change into `NeedsSignIn` (from no
    /// state, `SignedIn` or another need), which files a notice while an agent runs.
    fn set_auth(&mut self, server: &str, state: Option<McpAuthState>) -> Option<McpNeed> {
        let old = match state {
            Some(s) => self.auth_states.insert(server.to_owned(), s),
            None => self.auth_states.remove(server),
        };
        match state {
            Some(McpAuthState::NeedsSignIn(need)) if old != state => Some(need),
            _ => None,
        }
    }

    /// `server` is in `NeedsSignIn`.
    /// Whether `server`'s configured URL is https.
    fn on_https(&self, server: &str) -> bool {
        self.endpoints
            .iter()
            .any(|e| e.server == server && e.url.scheme() == "https")
    }

    /// Whether `server` is an `auth: null` server on plain http whose last challenge, under its
    /// current generation, was a 401 `Bearer`: it asks for a sign-in it cannot have.
    fn plain_http_bearer(&self, server: &str) -> bool {
        self.auth_kinds.get(server) == Some(&AuthKind::None)
            && !self.on_https(server)
            && self.challenges.get(server).is_some_and(|r| {
                r.generation == self.generation(server) && r.status == 401 && r.challenge.bearer
            })
    }

    fn needs_sign_in(&self, server: &str) -> bool {
        matches!(
            self.auth_states.get(server),
            Some(McpAuthState::NeedsSignIn(_))
        )
    }

    /// A new generation: answers in flight are not recorded. A paged list under way starts
    /// again with the next page read. The server's recorded challenge and sign-in state go with
    /// the old generation.
    fn bump(&mut self, server: &str) {
        let g = self.generations.entry(server.to_owned()).or_insert(0);
        *g = g.wrapping_add(1);
        self.challenges.remove(server);
        self.auth_states.remove(server);
        self.forced.remove(server);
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
                let listed: HashSet<&str> = o.tools.iter().map(|t| t.name.as_str()).collect();
                for name in pins.tools.keys() {
                    if !listed.contains(name.as_str()) {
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
        let watching = self.watch.get(server).is_some_and(Watch::blocks);
        let auto: Vec<String> = match (&pins, observed, &endpoint) {
            (Some(pins), Some(o), Some(e))
                if e.on
                    && !watching
                    && o.handshake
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

    /// Turns `server`'s read-only auto-allow off in memory, and queues the write of `mcp.json`
    /// and an `McpChanged` notice naming `changed` (pinned tool names) or its instructions for
    /// [`McpState::flush`], once the lock is released (M2).
    fn drop_auto(&mut self, server: &str, mut changed: Vec<String>, instructions: bool) {
        let Some(e) = self.endpoints.iter_mut().find(|e| e.server == server) else {
            return;
        };
        e.read_only_auto = false;
        let Some(pins) = e.pins.take() else { return };
        if let Some(f) = self.anytype_flags.get_mut(server) {
            f.read_only_auto = false;
            f.pins = None;
        }
        let mut seen = HashSet::new();
        changed.retain(|c| seen.insert(c.clone()));
        self.dropped.push(Dropped {
            server: server.to_owned(),
            pins,
            changed,
            instructions,
        });
    }

    /// Makes what `server`'s answers recorded unknown: its tools (`what` `Tools`), its
    /// handshake (`Handshake`), or both (`None`); then its defaults follow.
    fn unknown(&mut self, server: &str, what: Option<Observe>) {
        if let Some(o) = self.observed.get_mut(server) {
            if what != Some(Observe::Handshake) {
                o.clear_tools();
            }
            if what != Some(Observe::Tools) {
                o.handshake = None;
            }
        }
        if let Some(w) = self.watch.get_mut(server) {
            w.in_force.retain(|(_, k, _)| what.is_some_and(|w| w != *k));
        }
        self.apply(server, Vec::new());
    }

    /// Every pending answer of `server` is unreadable, and what its answers recorded unknown.
    fn taint(&mut self, server: &str) {
        let w = self.watch.entry(server.to_owned()).or_default();
        for p in &mut w.pending {
            p.conflicted = true;
        }
        self.unknown(server, None);
    }

    /// [`McpState::record_page_at`] under the lock: returns whether `generation` is current
    /// and whether the page was recorded as a list's first.
    fn record_page(
        &mut self,
        server: &str,
        generation: u64,
        page: Option<ToolsPage>,
    ) -> (bool, Option<bool>) {
        let current = self.generation(server) == generation;
        let mut changed = Vec::new();
        let mut first = None;
        match page.filter(|_| current) {
            None => {
                if let Some(o) = self.observed.get_mut(server) {
                    o.clear_tools();
                }
            }
            Some(page) => {
                let pins = self
                    .endpoints
                    .iter()
                    .find(|e| e.server == server && e.read_only_auto)
                    .and_then(|e| e.pins.clone());
                let entry = self.observed.entry(server.to_owned()).or_default();
                first = Some(!entry.listing);
                if !entry.listing {
                    entry.clear_tools();
                }
                entry.listed = true;
                entry.listing = page.more;
                let mut at: HashMap<String, usize> = entry
                    .tools
                    .iter()
                    .enumerate()
                    .map(|(i, t)| (t.name.clone(), i))
                    .collect();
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
                    match at.entry(tool.name.clone()) {
                        Entry::Occupied(i) => entry.tools[*i.get()] = tool,
                        Entry::Vacant(free) => {
                            free.insert(entry.tools.len());
                            entry.tools.push(tool);
                        }
                    }
                }
            }
        }
        self.apply(server, changed);
        (current, first)
    }

    /// [`McpState::record_handshake_at`] under the lock: returns whether it was recorded.
    fn record_handshake(
        &mut self,
        server: &str,
        generation: u64,
        instructions: Option<Option<String>>,
    ) -> bool {
        let current = self.generation(server) == generation;
        let recorded = match instructions.filter(|_| current) {
            Some(i) => {
                self.observed
                    .entry(server.to_owned())
                    .or_default()
                    .handshake = Some(Handshake::of(i));
                true
            }
            None => {
                if let Some(o) = self.observed.get_mut(server) {
                    o.handshake = None;
                }
                false
            }
        };
        self.apply(server, Vec::new());
        recorded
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

    /// The lock every read-modify-write of `config/mcp.json` holds (M1): saving, removing and
    /// toggling a server ([`crate::app::App`]), and writing a dropped auto-allow. Never held
    /// across an `.await`, nor while calling a method of this state that takes it (one that
    /// records or replaces anything).
    pub(crate) fn lock_store(&self) -> MutexGuard<'_, ()> {
        self.store.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Releases `inner`, then writes and notices the auto-allows dropped under it (M2), and
    /// tells the watchers.
    fn release(&self, mut inner: MutexGuard<'_, Inner>) {
        let dropped = std::mem::take(&mut inner.dropped);
        let sink = inner.sink.clone();
        drop(inner);
        for d in dropped {
            self.flush(&sink, d);
        }
        self.changed();
    }

    /// Writes dropped auto-allow `d` to `mcp.json` (only while the store still holds its pins:
    /// a newer opt-in stays) and files its `McpChanged` notice, replacing an open one for the
    /// server. A failed write or notice is logged: the auto-allow is off in memory either way,
    /// and a store that still holds the pins is checked again when the endpoints are next
    /// replaced.
    fn flush(&self, sink: &Sink, d: Dropped) {
        let server = &d.server;
        if let Some(dir) = &sink.config_dir {
            let store_lock = self.lock_store();
            let written = McpStore::open(dir).and_then(|mut store| {
                if store
                    .get(server)
                    .is_some_and(|s| s.read_only_auto && s.pins.as_ref() == Some(&*d.pins))
                {
                    store.set_read_only_auto(server, None)?;
                }
                Ok(())
            });
            drop(store_lock);
            if let Err(e) = written {
                log::warn!(target: "pidroid::mcp", "{server}: could not turn read-only auto-allow off: {e}");
            }
        }
        let text = changed_text(&d.changed, d.instructions);
        if let Some(policy) = sink.policy.upgrade() {
            let filed = policy.notices().and_then(|open| {
                for n in open {
                    if n.kind == NoticeKind::McpChanged && n.detail["server"] == *server {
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

    /// Makes `broker` (a starting agent's) the one whose read-only defaults follow this state,
    /// and gives it the read-only tools observed so far. An agent runs from now on. A dropped
    /// auto-allow is written to `config_dir`'s `mcp.json` and noticed in `policy`.
    pub fn attach_broker(
        &self,
        broker: &Arc<Broker>,
        config_dir: &Path,
        policy: &Arc<PolicyStore>,
    ) {
        let mut inner = self.lock();
        inner.broker = Arc::downgrade(broker);
        inner.sink = Sink {
            config_dir: Some(config_dir.to_owned()),
            policy: Arc::downgrade(policy),
        };
        inner.running = true;
        inner.apply_all();
        self.release(inner);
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
    /// The failure of an `auth: null` server on plain http after a 401 `Bearer` gets
    /// [`PLAIN_HTTP_SIGN_IN`] as its reason.
    pub(crate) fn report(&self, server: &str, mut status: ServerStatus) -> Option<Reported> {
        let mut inner = self.lock();
        if !inner.endpoints.iter().any(|e| e.server == server && e.on) {
            return None;
        }
        // Rust's own reason, from the 401 egress read, over the runtime's (final review M2).
        if status.state == "failed" && inner.plain_http_bearer(server) {
            status.error = Some(PLAIN_HTTP_SIGN_IN.to_owned());
        }
        let out = match status.state {
            "connected" => {
                inner.failing.remove(server);
                Reported::Connected
            }
            // A server that needs a sign-in has its own notice (`McpSignInNeeded`), filed
            // when egress read its 401 (before JS did): its failed connect files no other.
            "failed" if inner.needs_sign_in(server) => Reported::Nothing,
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
    ///
    /// The Anytype link's endpoint ([`Self::set_anytype`]) is kept in the list; any endpoint
    /// `endpoints` names for a configured Anytype server is left out.
    pub fn replace_endpoints(&self, endpoints: Vec<Endpoint>) {
        let inner = self.lock();
        let endpoints = inner.with_anytype(endpoints);
        self.replace_locked(inner, endpoints);
    }

    /// [`Self::replace_endpoints`] with the endpoints of `servers` (the store's), whose
    /// Anytype server's flags (on, read-only auto-allow, pins) also apply to its link's endpoint.
    pub fn replace_servers(&self, servers: &[McpServer]) {
        let mut inner = self.lock();
        inner.auth_kinds = servers
            .iter()
            .map(|s| (s.name.clone(), AuthKind::of(s)))
            .collect();
        inner.anytype_flags = servers
            .iter()
            .filter(|s| matches!(s.auth, Some(McpAuth::Anytype { .. })))
            .map(|s| {
                let flags = AnytypeFlags {
                    on: s.on,
                    read_only_auto: s.read_only_auto,
                    pins: s.pins.clone().map(Arc::new),
                };
                (s.name.clone(), flags)
            })
            .collect();
        let endpoints = inner.with_anytype(endpoints(servers));
        self.replace_locked(inner, endpoints);
    }

    /// The Anytype link's endpoint of server `server` (`None`: not `Ready`), merged into the
    /// endpoints ([`Self::replace_endpoints`]) while the store names `server` as an Anytype
    /// server. A new port or tier is a URL change (`DESIGN` A13): the server's generation is
    /// bumped and what was observed of it cleared, while its grants, read-only auto-allow and
    /// pins (the store's, keyed by name) stay; the next `tools/list` is checked against the pins.
    /// Every call tells the watchers.
    pub fn set_anytype(&self, server: &str, endpoint: Option<(SocketAddr, AnytypeTier)>) {
        let mut inner = self.lock();
        let base: Vec<Endpoint> = inner
            .endpoints
            .iter()
            .filter(|e| e.server != server)
            .cloned()
            .collect();
        match endpoint {
            Some((addr, tier)) => inner.anytype = Some((server.to_owned(), addr, tier)),
            None => {
                if inner.anytype.as_ref().is_some_and(|a| a.0 == server) {
                    inner.anytype = None;
                }
            }
        }
        let endpoints = inner.with_anytype(base);
        self.replace_locked(inner, endpoints);
    }

    fn replace_locked(&self, mut inner: MutexGuard<'_, Inner>, endpoints: Vec<Endpoint>) {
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
            // Anything in the runtime's `mcp_config` entry: the runtime reconnects the server on
            // any change to it (`askAlways`, `localNetwork` included), so its last report is stale
            // until it reports again (Task 5 fix round 1).
            if new.is_none_or(|n| {
                n.url != old.url
                    || n.on != old.on
                    || n.read_only_auto != old.read_only_auto
                    || n.local_network != old.local_network
            }) {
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
        self.release(inner);
    }

    /// The endpoint, of a server that is on, whose URL is exactly `url` (normalized, with its
    /// query; the fragment is ignored). An `Http` server that would reach the live Anytype socket counts as off.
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

    /// The live Anytype endpoint (`kind` [`EndpointKind::Anytype`]), while the link is `Ready`.
    pub fn anytype_endpoint(&self) -> Option<Endpoint> {
        self.lock().anytype_endpoint().cloned()
    }

    /// Whether server `server` is an `Http` server that would reach the live Anytype socket:
    /// it is treated as off meanwhile, and Settings shows [`ANYTYPE_COLLISION`].
    pub fn in_use_by_anytype(&self, server: &str) -> bool {
        let inner = self.lock();
        let Some(EndpointKind::Anytype { addr }) = inner.anytype_endpoint().map(|e| e.kind) else {
            return false;
        };
        inner
            .endpoints
            .iter()
            .any(|e| e.server == server && e.collides_with(addr))
    }

    /// The endpoints of every configured server, on or off, whose URL has `url`'s origin. An
    /// `Http` server that would reach the live Anytype socket is listed as off.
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
    ///
    /// `shown` is [`McpPins::digest`] of what the server page showed ([`Self::shown`]): turning
    /// auto-allow on is refused with [`TOOLS_CHANGED`] when the pins taken now differ (a re-list
    /// landed after the page last drew), so nothing is pinned that the user did not see.
    pub fn set_read_only_auto(
        &self,
        config_dir: &Path,
        server: &str,
        on: bool,
        shown: Option<&str>,
    ) -> Result<(), McpError> {
        let store_lock = self.lock_store();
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
            let pins = McpPins {
                tools: o.tools.iter().map(|t| (t.name.clone(), t.digest)).collect(),
                instructions: h.digest,
            };
            if shown != Some(pins.digest().as_str()) {
                return Err(McpError::Invalid(TOOLS_CHANGED.into()));
            }
            Some(pins)
        } else {
            None
        };
        store.set_read_only_auto(server, pins)?;
        let servers = store.servers();
        drop(store_lock);
        self.replace_servers(&servers);
        Ok(())
    }

    /// What the server page shows of `server`, read under one lock: the tools observed, the last
    /// handshake, and the digest of the pins "Allow read-only tools without asking" would take
    /// from them ([`McpPins::digest`]; `None` before a tool list and a handshake were read).
    pub fn shown(&self, server: &str) -> (Vec<ObservedTool>, Option<Handshake>, Option<String>) {
        let inner = self.lock();
        let Some(o) = inner.observed.get(server) else {
            return (Vec::new(), None, None);
        };
        let digest = o.handshake.as_ref().filter(|_| o.listed).map(|h| {
            McpPins {
                tools: o.tools.iter().map(|t| (t.name.clone(), t.digest)).collect(),
                instructions: h.digest,
            }
            .digest()
        });
        (o.tools.clone(), o.handshake.clone(), digest)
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

    /// A sign-in to `server` was stored, signed out or expired (Phase 5 D17, preflight F12): a
    /// new generation, so answers in flight are not recorded and the next `tools/list` is compared
    /// with the pins again, and the sign-in state `state` (`SignedIn` after a sign-in), set
    /// under the same lock, so no 401 of the new generation lands between them. Unlike
    /// [`Self::forget`], what was observed and the read-only set stay until that answer. The
    /// caller replaces the servers ([`Self::replace_servers`]) first, so the new generation is
    /// read with the server's new auth kind.
    ///
    /// A change into `NeedsSignIn` (a renewal refused for good, Task 10) files the server's
    /// notice as [`Self::set_auth_state`] does.
    pub(crate) fn bump_auth(&self, server: &str, state: Option<McpAuthState>) {
        let inner = self.lock();
        self.bump_auth_locked(inner, server, state);
    }

    /// [`Self::bump_auth`], only while `server`'s generation is still `generation`: a renewal
    /// refused for good, decided across an `.await`, never marks a server that a sign-in (or a
    /// sign-out, or a save) moved on meanwhile (final review M1). Returns whether it bumped.
    pub(crate) fn bump_auth_at(
        &self,
        server: &str,
        generation: u64,
        state: Option<McpAuthState>,
    ) -> bool {
        let inner = self.lock();
        if inner.generation(server) != generation {
            return false;
        }
        self.bump_auth_locked(inner, server, state);
        true
    }

    fn bump_auth_locked(
        &self,
        mut inner: MutexGuard<'_, Inner>,
        server: &str,
        state: Option<McpAuthState>,
    ) {
        inner.bump(server);
        self.set_auth_locked(inner, server, state);
        #[cfg(feature = "test-hooks")]
        {
            let hook = self
                .after_bump_auth
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            if let Some(hook) = hook {
                hook(server);
            }
        }
    }

    /// Test-only: `hook` runs after every [`Self::bump_auth`] (a sign-in stored, a sign-out),
    /// once the new generation and state are set and before the caller goes on.
    #[cfg(feature = "test-hooks")]
    pub fn debug_after_bump_auth(&self, hook: Option<BumpHook>) {
        *self
            .after_bump_auth
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = hook;
    }

    /// Dismisses server `server`'s open `McpSignInNeeded` notices in `policy` (it signed in),
    /// serialized with their filing.
    pub(crate) fn dismiss_sign_in_notices(
        &self,
        policy: &PolicyStore,
        server: &str,
    ) -> Result<(), crate::policy::PolicyError> {
        let _notices = self
            .sign_in_notices
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        dismiss_sign_in_notices(policy, server)
    }

    /// Records challenge `rec` that egress read on `server`'s endpoint hop (a 401, or a 403
    /// `insufficient_scope`; [`crate::egress::mcp::record_challenge`]), when `rec.generation` is
    /// the server's current one and the server is not Anytype's (an Anytype 401 is the link's to
    /// reconnect, never a sign-in). Then, P4: an `auth: null` server on https answering 401
    /// with a `Bearer` challenge needs a sign-in (on plain http it cannot have one: its failed
    /// connect says so instead, final review M2), and an `oauth` server answering 403
    /// `insufficient_scope` with one needs more access ([`Self::set_auth_state`]). An `oauth`
    /// 401 is the renewal's (Tasks 10–11).
    pub fn record_challenge(&self, server: &str, rec: RecordedChallenge) {
        let mut inner = self.lock();
        let anytype = inner.anytype_flags.contains_key(server)
            || inner.auth_kinds.get(server) == Some(&AuthKind::Anytype)
            || inner
                .endpoints
                .iter()
                .any(|e| e.server == server && matches!(e.kind, EndpointKind::Anytype { .. }));
        if anytype || inner.generation(server) != rec.generation {
            return;
        }
        let c = &rec.challenge;
        let need = match inner.auth_kinds.get(server) {
            // Sign-in needs https (discovery refuses anything else): a plain http server's 401
            // stays a connect failure, worded by `report` (final review M2).
            Some(AuthKind::None) if rec.status == 401 && c.bearer && inner.on_https(server) => {
                Some(McpNeed::SignIn)
            }
            Some(AuthKind::OAuth)
                if rec.status == 403
                    && c.bearer
                    && c.error.as_deref() == Some("insufficient_scope") =>
            {
                Some(McpNeed::MoreAccess)
            }
            _ => None,
        };
        inner.challenges.insert(server.to_owned(), rec);
        match need {
            Some(need) => {
                self.set_auth_locked(inner, server, Some(McpAuthState::NeedsSignIn(need)))
            }
            None => drop(inner),
        }
    }

    /// `server`'s last challenge recorded under its current generation.
    pub fn challenge(&self, server: &str) -> Option<RecordedChallenge> {
        self.lock().challenges.get(server).cloned()
    }

    /// `server`'s sign-in state under its current generation; `None` when Rust knows nothing
    /// beyond what its stored credential says.
    pub fn auth_state(&self, server: &str) -> Option<McpAuthState> {
        self.lock().auth_states.get(server).copied()
    }

    /// Sets `server`'s sign-in state, and tells the watchers. A change into `NeedsSignIn` while
    /// an agent runs files one `McpSignInNeeded` notice `{server, need}`, unless one is open for
    /// the server. A sign-in dismisses it ([`Self::dismiss_sign_in_notices`]).
    pub fn set_auth_state(&self, server: &str, state: Option<McpAuthState>) {
        let inner = self.lock();
        self.set_auth_locked(inner, server, state);
    }

    /// [`Self::set_auth_state`], only while `server`'s generation is still `generation` (a
    /// decision taken before an `.await` must not land on a newer sign-in). Returns whether it
    /// was set.
    pub(crate) fn set_auth_state_at(
        &self,
        server: &str,
        generation: u64,
        state: Option<McpAuthState>,
    ) -> bool {
        let inner = self.lock();
        if inner.generation(server) != generation {
            return false;
        }
        self.set_auth_locked(inner, server, state);
        true
    }

    fn set_auth_locked(
        &self,
        mut inner: MutexGuard<'_, Inner>,
        server: &str,
        state: Option<McpAuthState>,
    ) {
        let into = inner.set_auth(server, state);
        let running = inner.running;
        let policy = running.then(|| inner.sink.policy.clone());
        drop(inner);
        if let (Some(need), Some(policy)) = (into, policy.and_then(|p| p.upgrade())) {
            let _notices = self
                .sign_in_notices
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Err(e) = file_sign_in_notice(&policy, server, need) {
                log::warn!(target: "pidroid::mcp", "{server}: could not file the McpSignInNeeded notice: {e}");
            }
        }
        // `mcp_config` leaves a server that needs a sign-in out: the runtime drops it now, not
        // at its next read (Tasks 9–11 carry).
        if into.is_some() && running {
            self.nudge();
        }
        self.changed();
    }

    /// Makes `hook` what tells the running runtime that `mcp_config` changed (`mcpChanged`):
    /// the starting agent's. A server that changes into `NeedsSignIn` calls it, whether egress
    /// read a challenge, a renewal was refused for good, or `mcp_unauthorized` decided.
    pub(crate) fn set_nudge(&self, hook: Option<NudgeHook>) {
        *self.nudge.lock().unwrap_or_else(|e| e.into_inner()) = hook;
    }

    /// Calls the hook [`Self::set_nudge`] set, if any. Holds no lock of this state.
    fn nudge(&self) {
        let hook = self.nudge.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(hook) = hook {
            hook();
        }
    }

    /// Whether server `server` is configured with `auth: oauth` (an MCP sign-in).
    pub fn is_oauth(&self, server: &str) -> bool {
        self.lock().auth_kinds.get(server) == Some(&AuthKind::OAuth)
    }

    /// The SHA-256 of the access token a forced renewal of `server` last stored under its
    /// current generation ([`crate::signin::refresh::Refresher::force_mcp`]): a 401 on that
    /// token is not renewed again (`mcp_unauthorized`, Task 11).
    pub(crate) fn forced(&self, server: &str) -> Option<[u8; 32]> {
        self.lock().forced.get(server).copied()
    }

    /// Records that a forced renewal of `server` stored the access token whose SHA-256 is
    /// `hash`, under the current generation ([`Self::forced`]).
    pub(crate) fn set_forced(&self, server: &str, hash: [u8; 32]) {
        self.lock().forced.insert(server.to_owned(), hash);
    }

    /// Records one page of `server`'s `tools/list` answer under its current generation
    /// ([`Self::record_page_at`]), as the last page of its list.
    pub fn record_page(&self, server: &str, tools: Vec<ObservedTool>) {
        let generation = self.generation(server);
        self.record_page_at(server, generation, Some(ToolsPage { tools, more: false }));
    }

    /// Records one page of `server`'s `tools/list` answer, as egress read it, whatever request
    /// JS sent (F4). A page read after the last page of a list starts a new list; one read
    /// while a list is under way (the last page had a `nextCursor`) adds to it. A tool whose
    /// name breaks the capability identifier rule is left out and counted as skipped; a name
    /// seen already in this list takes the later tool. Each tool is checked against its pin as its page arrives, and a list's last page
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
        let (current, _) = inner.record_page(server, generation, page);
        self.release(inner);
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
        inner.record_handshake(server, generation, instructions);
        self.release(inner);
        current
    }

    /// A fresh token for an answer body egress watches.
    pub(crate) fn body_token(&self) -> u64 {
        let mut inner = self.lock();
        inner.tokens += 1;
        inner.tokens
    }

    /// An observed request to `server` with JSON-RPC id `id` was classified: until its answer
    /// is recorded ([`Self::conclude_observe`]) nothing of the server runs without asking.
    /// Returns its token, also its body's. It starts conflicted when a response with its id was
    /// seen in a body still open, or a body Rust cannot follow is open.
    fn begin_observe(&self, server: &str, id: &Value) -> (u64, Option<RpcId>) {
        let mut inner = self.lock();
        inner.tokens += 1;
        let token = inner.tokens;
        let id = RpcId::of_request(id);
        let w = inner.watch.entry(server.to_owned()).or_default();
        let conflicted = !w.blind.is_empty()
            || id.as_ref().is_none_or(|r| {
                w.seen
                    .iter()
                    .any(|(seen, _)| observe::id_match(seen, r) != observe::IdMatch::No)
            });
        // A request that reuses the id of an answer in force (a new client): not a duplicate.
        w.in_force.retain(|(i, _, _)| Some(i) != id.as_ref());
        if let Some(id) = &id {
            w.sent(id.clone());
        }
        w.pending.push(PendingObserve {
            token,
            id: id.clone(),
            conflicted,
        });
        inner.apply(server, Vec::new());
        self.release(inner);
        (token, id)
    }

    /// Records the answer of observed request `token` ([`Self::begin_observe`]): `response`,
    /// unless it was conflicted, or `None` (unreadable).
    fn conclude_observe(
        &self,
        server: &str,
        token: u64,
        generation: u64,
        what: Observe,
        response: Option<&Value>,
    ) {
        let mut inner = self.lock();
        let w = inner.watch.entry(server.to_owned()).or_default();
        let pending = w
            .pending
            .iter()
            .position(|p| p.token == token)
            .map(|i| w.pending.remove(i));
        let blind = !w.blind.is_empty();
        let (ok, id) = match pending {
            Some(p) => (!p.conflicted && !blind, p.id),
            None => (false, None),
        };
        let response = response.filter(|_| ok);
        let recorded = match what {
            Observe::Tools => {
                let page = response.and_then(observe::tools_page);
                match inner.record_page(server, generation, page) {
                    (true, Some(first)) => Some(first),
                    _ => None,
                }
            }
            Observe::Handshake => {
                let instructions = response.and_then(observe::handshake_instructions);
                inner
                    .record_handshake(server, generation, instructions)
                    .then_some(true)
            }
        };
        let w = inner.watch.entry(server.to_owned()).or_default();
        match recorded {
            // A list's first page, or a handshake, replaces what was in force.
            Some(first) => {
                if first {
                    w.in_force.retain(|(_, k, _)| *k != what);
                }
                if let Some(id) = id {
                    w.in_force.push((id, what, token));
                }
            }
            None => w.in_force.retain(|(_, k, _)| *k != what),
        }
        self.release(inner);
    }

    /// A request with JSON-RPC id `id` to `server` was classified (fix round 2): a response
    /// with its id is no longer a stray. `new_client`: it is an `initialize`, so the ids of the
    /// client before are forgotten.
    pub(crate) fn sent_request(&self, server: &str, id: &Value, new_client: bool) {
        let mut inner = self.lock();
        let w = inner.watch.entry(server.to_owned()).or_default();
        if new_client {
            w.sent.clear();
        }
        if let Some(id) = RpcId::of_request(id) {
            w.sent(id);
        }
    }

    /// A response with id `id` came in body `body` of `server` (any but the one its own
    /// request's answer took): a pending answer with that id is unreadable, and one recorded
    /// from another body is made unknown. One whose id names no request Rust classified for
    /// the current client taints the server (fix round 2).
    pub(crate) fn seen_response(&self, server: &str, body: u64, id: &Value) {
        let mut inner = self.lock();
        let w = inner.watch.entry(server.to_owned()).or_default();
        let names = |r: &RpcId| observe::id_match(id, r) != observe::IdMatch::No;
        let stray = !w.sent.iter().any(names);
        for p in &mut w.pending {
            if p.token != body && p.id.as_ref().is_none_or(names) {
                p.conflicted = true;
            }
        }
        let stale: Vec<Observe> = w
            .in_force
            .iter()
            .filter(|(r, _, b)| *b != body && names(r))
            .map(|(_, k, _)| *k)
            .collect();
        if w.seen.len() >= MAX_SEEN {
            w.seen.remove(0);
        }
        w.seen.push((id.clone(), body));
        for what in stale {
            inner.unknown(server, Some(what));
        }
        if stray {
            inner.taint(server);
        }
        self.release(inner);
    }

    /// Body `body` of `server` held a message JS may read that Rust cannot (an event it cannot
    /// decode or parse): every pending answer is unreadable, and what was recorded unknown.
    pub(crate) fn taint(&self, server: &str) {
        let mut inner = self.lock();
        inner.taint(server);
        self.release(inner);
    }

    /// Rust stopped following body `body` of `server` while JS may still read it: as
    /// [`Self::taint`], and until the body ends nothing of the server runs without asking and
    /// no answer is recorded.
    pub(crate) fn blind(&self, server: &str, body: u64) {
        let mut inner = self.lock();
        inner
            .watch
            .entry(server.to_owned())
            .or_default()
            .blind
            .insert(body);
        inner.taint(server);
        self.release(inner);
    }

    /// Body `body` of `server` ended: its response ids and blindness go.
    pub(crate) fn end_body(&self, server: &str, body: u64) {
        let mut inner = self.lock();
        let Some(w) = inner.watch.get_mut(server) else {
            return;
        };
        w.seen.retain(|(_, b)| *b != body);
        if w.blind.remove(&body) {
            inner.apply(server, Vec::new());
            self.release(inner);
        }
    }
}

/// An observed request's answer, from classification until it is recorded (C2): created when
/// egress classifies the request ([`McpState::begin_observe`]); [`Self::conclude`] records the
/// response its own body yields, and every other end (dropped: an error, a status that is not
/// 2xx, a redirect, a body without the response) records it unreadable.
pub struct Pending {
    state: Arc<McpState>,
    pub(crate) server: String,
    pub(crate) token: u64,
    pub(crate) id: Option<RpcId>,
    what: Observe,
    generation: u64,
    done: bool,
}

impl std::fmt::Debug for Pending {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pending")
            .field("server", &self.server)
            .field("token", &self.token)
            .finish_non_exhaustive()
    }
}

impl Pending {
    /// The answer of a request to `server` with id `id`, of kind `what`, classified under
    /// generation `generation`.
    pub fn begin(
        state: &Arc<McpState>,
        server: &str,
        id: &Value,
        what: Observe,
        generation: u64,
    ) -> Self {
        let (token, id) = state.begin_observe(server, id);
        Self {
            state: state.clone(),
            server: server.to_owned(),
            token,
            id,
            what,
            generation,
            done: false,
        }
    }

    /// Recorded already.
    pub fn done(&self) -> bool {
        self.done
    }

    /// Records `response` (`None`: unreadable), once.
    pub fn conclude(&mut self, response: Option<&Value>) {
        if std::mem::replace(&mut self.done, true) {
            return;
        }
        self.state.conclude_observe(
            &self.server,
            self.token,
            self.generation,
            self.what,
            response,
        );
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.conclude(None);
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
