//! MCP servers over HTTP (plan 2e): the server store ([`config`]) and what Rust knows of each
//! server while PiDroid runs ([`McpState`]).

pub mod config;

pub use config::{
    binding, check_token, secret_name, McpAuth, McpError, McpServer, McpStore, SaveEffect,
    CONFIG_VERSION, MAX_MCP_SERVERS,
};

/// What Rust knows of the configured servers while the process runs, one per
/// [`crate::app::App`]. It holds nothing yet: the endpoints, the tools observed in `tools/list`
/// answers and the runtime's status per server come with MCP-aware egress (plan 2e Task 4).
#[derive(Debug, Default)]
pub struct McpState {}

impl McpState {
    /// Forgets what was observed of server `server` (its read-only tool set), so a server saved
    /// later under the same name inherits nothing (decision 12). Nothing is observed yet, so
    /// there is nothing to forget.
    pub fn forget(&self, server: &str) {
        let _ = server;
    }
}
