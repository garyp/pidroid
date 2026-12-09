//! MCP sign-in (Phase 5): an `oauth` server's credential is a sealed
//! [`crate::secrets::OAuthCredential`] under [`super::secret_name`], with method
//! [`MCP_OAUTH_METHOD`] and the non-secret details of [`meta::McpMeta`] in its `meta`. Tokens
//! never leave Rust; `mcp.json` holds only "this server signs in" ([`super::McpAuth::OAuth`]).

pub mod client;
pub mod discovery;
pub mod meta;
pub mod rules;
pub mod token;

pub use meta::{McpMeta, Registration};

use client::ClientChoice;
use discovery::Discovered;

/// What an MCP sign-in found before the browser opens (plan P7): discovery's result and the
/// client it chose, for server `server`. The sign-in session's `Mcp` target.
#[derive(Debug, Clone)]
pub(crate) struct McpPlan {
    /// The server's name in `mcp.json`.
    pub server: String,
    /// The server's URL as `mcp.json` holds it: the sign-in is stored only while it still is.
    pub url: String,
    /// "On my local network": the token request's scope (D9).
    pub local_network: bool,
    /// The server's generation when the sign-in started.
    pub generation: u64,
    pub discovered: Discovered,
    pub client: ClientChoice,
}

impl McpPlan {
    /// The non-secret details the stored credential keeps.
    pub fn meta(&self) -> McpMeta {
        McpMeta {
            issuer: self.discovered.issuer.clone(),
            token_endpoint: self.discovered.metadata.token_endpoint.to_string(),
            client_id: self.client.client_id.clone(),
            registration: self.client.registration,
            redirect_uri: self.client.redirect_uri.clone(),
            resource: self.discovered.resource.clone(),
            server_url: self.url.clone(),
            shown_host: crate::signin::session::shown_host(
                &self.discovered.metadata.authorization_endpoint,
            ),
        }
    }

    /// The `auth.clientId` this sign-in used: the preset's, else none.
    pub fn preset(&self) -> Option<&str> {
        (self.client.registration == Registration::Preset).then_some(self.client.client_id.as_str())
    }
}

/// The credential method of an MCP sign-in, and its binding's `method`.
pub const MCP_OAUTH_METHOD: &str = "mcp_oauth";
