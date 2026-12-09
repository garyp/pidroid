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

/// The credential method of an MCP sign-in, and its binding's `method`.
pub const MCP_OAUTH_METHOD: &str = "mcp_oauth";
