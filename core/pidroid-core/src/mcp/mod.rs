//! MCP servers over HTTP (plan 2e): the server store ([`config`]), what Rust knows of each
//! server while PiDroid runs ([`McpState`]) and the `tools/list` observer ([`observe`]).

pub mod config;
pub mod observe;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock, Weak};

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

/// A server that is on, as egress matches requests against it (plan 2e decisions 3 and 11).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub server: String,
    /// The server's URL, normalized (no fragment: the store refuses one).
    pub url: Url,
    /// "On my local network": egress may connect to a private address for this URL only.
    pub local_network: bool,
    /// "Ask before every tool": the server's read-only marks are ignored.
    pub ask_always: bool,
}

impl Endpoint {
    /// Server `s`'s endpoint, when it is on and its URL parses.
    pub fn of(s: &McpServer) -> Option<Self> {
        if !s.on {
            return None;
        }
        Some(Self {
            server: s.name.clone(),
            url: Url::parse(&s.url).ok()?,
            local_network: s.local_network,
            ask_always: s.ask_always,
        })
    }
}

/// The endpoints of the servers in `servers` that are on.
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
/// [`crate::agent::AgentConfig::mcp`], and so with egress): the endpoints of the servers that
/// are on, and the tools egress observed in each server's `tools/list` answers.
///
/// The read-only tools of a server whose endpoint does not ask before every tool are the
/// broker's read-only defaults ([`Broker::set_mcp_read_only`]): set from what egress saw, never
/// from JS (Review Focus 2).
#[derive(Default)]
pub struct McpState {
    endpoints: RwLock<Vec<Endpoint>>,
    observed: Mutex<HashMap<String, Observed>>,
    /// The running agent's broker; weak, so a stopped agent's broker (and its data directory
    /// lock) is not kept alive by the app.
    broker: Mutex<Weak<Broker>>,
}

impl std::fmt::Debug for McpState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpState")
            .field(
                "endpoints",
                &*self.endpoints.read().unwrap_or_else(|e| e.into_inner()),
            )
            .finish_non_exhaustive()
    }
}

impl McpState {
    /// Makes `broker` (a starting agent's) the one whose read-only defaults follow this state,
    /// and gives it the read-only tools observed so far.
    pub fn attach_broker(&self, broker: &Arc<Broker>) {
        *self.broker.lock().unwrap_or_else(|e| e.into_inner()) = Arc::downgrade(broker);
        self.apply_all();
    }

    /// Replaces the endpoints (the servers that are on), then re-applies every server's
    /// read-only defaults: a server turned off, or now asking before every tool, has none.
    pub fn replace_endpoints(&self, endpoints: Vec<Endpoint>) {
        *self.endpoints.write().unwrap_or_else(|e| e.into_inner()) = endpoints;
        self.apply_all();
    }

    /// The endpoint whose URL is exactly `url` (normalized, with its query; the fragment is
    /// ignored).
    pub fn endpoint_for(&self, url: &Url) -> Option<Endpoint> {
        let mut url = url.clone();
        url.set_fragment(None);
        self.endpoints
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|e| e.url == url)
            .cloned()
    }

    /// The endpoint of server `server`, if it is on.
    fn endpoint_of(&self, server: &str) -> Option<Endpoint> {
        self.endpoints
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|e| e.server == server)
            .cloned()
    }

    /// The tools observed for `server` and how many were skipped for their names.
    pub fn observed(&self, server: &str) -> (Vec<ObservedTool>, u32) {
        let observed = self.observed.lock().unwrap_or_else(|e| e.into_inner());
        observed
            .get(server)
            .map(|o| (o.tools.clone(), o.skipped))
            .unwrap_or_default()
    }

    /// Forgets what was observed of `server`, and the broker its read-only set, so a server
    /// saved later under the same name inherits nothing (decision 12).
    pub fn forget(&self, server: &str) {
        self.observed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(server);
        if let Some(broker) = self.broker() {
            broker.forget_mcp(server);
        }
    }

    /// Records one page of `server`'s `tools/list` answer, as egress read it: the first page
    /// replaces what was known, a later one (`params.cursor`) adds to it. A tool whose name
    /// breaks the capability identifier rule is left out and counted as skipped; a name seen
    /// already and tools past [`MAX_MCP_TOOLS`] are left out. The broker's read-only defaults
    /// for the server then follow (none when it asks before every tool or is off).
    pub fn record_page(&self, server: &str, first_page: bool, tools: Vec<ObservedTool>) {
        {
            let mut observed = self.observed.lock().unwrap_or_else(|e| e.into_inner());
            let entry = observed.entry(server.to_owned()).or_default();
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
        }
        self.apply(server);
    }

    fn broker(&self) -> Option<Arc<Broker>> {
        self.broker
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .upgrade()
    }

    /// Sets the broker's read-only defaults of every server observed.
    fn apply_all(&self) {
        let servers: Vec<String> = self
            .observed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .cloned()
            .collect();
        for s in servers {
            self.apply(&s);
        }
    }

    /// Sets the broker's read-only defaults of `server`: the tools it marked read-only, when
    /// it is on and does not ask before every tool; none otherwise.
    fn apply(&self, server: &str) {
        let Some(broker) = self.broker() else {
            return;
        };
        let trusted = self.endpoint_of(server).is_some_and(|e| !e.ask_always);
        if !trusted {
            broker.forget_mcp(server);
            return;
        }
        let read_only: Vec<String> = self
            .observed(server)
            .0
            .into_iter()
            .filter(|t| t.read_only)
            .map(|t| t.name)
            .collect();
        broker.set_mcp_read_only(server, read_only);
    }
}
