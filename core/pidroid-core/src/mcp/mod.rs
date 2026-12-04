//! MCP servers over HTTP (plan 2e): the server store ([`config`]), what Rust knows of each
//! server while PiDroid runs ([`McpState`]) and the `tools/list` observer ([`observe`]).

pub mod config;
pub mod observe;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

use url::Url;

pub use config::{
    binding, check_token, secret_name, McpAuth, McpError, McpServer, McpStore, SaveEffect,
    CONFIG_VERSION, MAX_MCP_SERVERS,
};
pub use observe::{parse_tools_list, MAX_OBSERVED_BYTES};

use crate::broker::capability::is_identifier;
use crate::broker::Broker;

/// Most tools Rust keeps per server (plan 2e "Caps and values", `MAX_MCP_TOOLS`).
pub const MAX_MCP_TOOLS: usize = 256;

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
    /// "Ask before every tool": the server's read-only marks are ignored.
    pub ask_always: bool,
}

impl Endpoint {
    /// Server `s`'s endpoint, when its URL parses.
    pub fn of(s: &McpServer) -> Option<Self> {
        Some(Self {
            server: s.name.clone(),
            url: Url::parse(&s.url).ok()?,
            on: s.on,
            local_network: s.local_network,
            ask_always: s.ask_always,
        })
    }
}

/// The endpoints of the servers in `servers`, on or off.
pub fn endpoints(servers: &[McpServer]) -> Vec<Endpoint> {
    servers.iter().filter_map(Endpoint::of).collect()
}

/// One tool of a server's `tools/list` answer, as Rust read it. `title` and `description` are
/// the server's text (untrusted), cut to 256 characters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObservedTool {
    pub name: String,
    pub title: Option<String>,
    pub description: Option<String>,
    /// The server marked it `annotations.readOnlyHint: true`.
    pub read_only: bool,
}

#[derive(Debug, Default, Clone)]
struct Observed {
    tools: Vec<ObservedTool>,
    /// Tools left out because their names break the capability identifier rule.
    skipped: u32,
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
#[derive(Default)]
pub struct McpState {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    endpoints: Vec<Endpoint>,
    observed: HashMap<String, Observed>,
    generations: HashMap<String, u64>,
    /// The running agent's broker; weak, so a stopped agent's broker (and its data directory
    /// lock) is not kept alive by the app.
    broker: Weak<Broker>,
}

impl Inner {
    fn generation(&self, server: &str) -> u64 {
        self.generations.get(server).copied().unwrap_or(0)
    }

    fn bump(&mut self, server: &str) {
        let g = self.generations.entry(server.to_owned()).or_insert(0);
        *g = g.wrapping_add(1);
    }

    /// Sets the broker's read-only defaults of `server`: the tools it marked read-only, when
    /// it is on and does not ask before every tool; none otherwise.
    fn apply(&self, server: &str) {
        let Some(broker) = self.broker.upgrade() else {
            return;
        };
        let trusted = self
            .endpoints
            .iter()
            .any(|e| e.server == server && e.on && !e.ask_always);
        let read_only: Vec<String> = match self.observed.get(server) {
            Some(o) if trusted => o
                .tools
                .iter()
                .filter(|t| t.read_only)
                .map(|t| t.name.clone())
                .collect(),
            _ => Vec::new(),
        };
        if read_only.is_empty() {
            broker.forget_mcp(server);
        } else {
            broker.set_mcp_read_only(server, read_only);
        }
    }

    fn apply_all(&self) {
        let mut servers: Vec<&String> = self.observed.keys().collect();
        servers.extend(self.endpoints.iter().map(|e| &e.server));
        servers.sort();
        servers.dedup();
        for s in servers {
            self.apply(s);
        }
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

    /// Makes `broker` (a starting agent's) the one whose read-only defaults follow this state,
    /// and gives it the read-only tools observed so far.
    pub fn attach_broker(&self, broker: &Arc<Broker>) {
        let mut inner = self.lock();
        inner.broker = Arc::downgrade(broker);
        inner.apply_all();
    }

    /// Replaces the configured servers' endpoints. A server whose endpoint changed (URL, on,
    /// local network, ask always) or went gets a new generation; then every server's
    /// read-only defaults are re-applied: one turned off, or now asking before every tool,
    /// has none.
    pub fn replace_endpoints(&self, endpoints: Vec<Endpoint>) {
        let mut inner = self.lock();
        let mut changed: Vec<String> = Vec::new();
        for old in &inner.endpoints {
            if !endpoints.contains(old) {
                changed.push(old.server.clone());
            }
        }
        for new in &endpoints {
            if !inner.endpoints.contains(new) {
                changed.push(new.server.clone());
            }
        }
        for s in &changed {
            inner.bump(s);
        }
        inner.endpoints = endpoints;
        inner.apply_all();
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

    /// The tools observed for `server` and how many were skipped for their names.
    pub fn observed(&self, server: &str) -> (Vec<ObservedTool>, u32) {
        self.lock()
            .observed
            .get(server)
            .map(|o| (o.tools.clone(), o.skipped))
            .unwrap_or_default()
    }

    /// Forgets what was observed of `server`, and the broker its read-only set, so a server
    /// saved later under the same name inherits nothing (decision 12). Answers in flight are
    /// not recorded (a new generation).
    pub fn forget(&self, server: &str) {
        let mut inner = self.lock();
        inner.bump(server);
        inner.observed.remove(server);
        if let Some(broker) = inner.broker.upgrade() {
            broker.forget_mcp(server);
        }
    }

    /// Records one page of `server`'s `tools/list` answer under its current generation
    /// ([`Self::record_page_at`]).
    pub fn record_page(&self, server: &str, first_page: bool, tools: Vec<ObservedTool>) {
        let generation = self.generation(server);
        self.record_page_at(server, generation, first_page, tools);
    }

    /// Records one page of `server`'s `tools/list` answer, as egress read it, if `server` is
    /// still in `generation` (else returns `false` and changes nothing): the first page
    /// replaces what was known, a later one (`params.cursor`) adds to it. A tool whose name
    /// breaks the capability identifier rule is left out and counted as skipped; a name seen
    /// already and tools past [`MAX_MCP_TOOLS`] are left out. The broker's read-only defaults
    /// for the server then follow (none when it asks before every tool or is off).
    pub fn record_page_at(
        &self,
        server: &str,
        generation: u64,
        first_page: bool,
        tools: Vec<ObservedTool>,
    ) -> bool {
        let mut inner = self.lock();
        if inner.generation(server) != generation {
            return false;
        }
        let entry = inner.observed.entry(server.to_owned()).or_default();
        if first_page {
            *entry = Observed::default();
        }
        for tool in tools {
            if !is_identifier(&tool.name) {
                entry.skipped = entry.skipped.saturating_add(1);
            } else if entry.tools.len() < MAX_MCP_TOOLS
                && !entry.tools.iter().any(|t| t.name == tool.name)
            {
                entry.tools.push(tool);
            }
        }
        inner.apply(server);
        true
    }
}

/// `url` without its fragment.
pub(crate) fn without_fragment(url: &Url) -> Url {
    let mut url = url.clone();
    url.set_fragment(None);
    url
}
