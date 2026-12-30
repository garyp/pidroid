//! The MCP server store, `<data>/config/mcp.json` (plan 2e decisions 1, 10–12).
//!
//! ```json
//! {"version":4,"servers":[{"name":"docs","url":"https://mcp.example.com/v1/mcp",
//!   "description":"","on":true,"localNetwork":false,"readOnlyAuto":true,
//!   "pins":{"tools":{"search":"<64 hex>"},"instructions":"<64 hex>"},
//!   "auth":{"kind":"token","header":"authorization","prefix":"Bearer "}},
//!  {"name":"sentry","url":"https://mcp.sentry.dev/mcp","description":"","on":true,
//!   "localNetwork":false,"readOnlyAuto":false,"pins":null,
//!   "auth":{"kind":"oauth","clientId":null}},
//!  {"name":"anytype","url":null,"description":"...","on":true,"localNetwork":false,
//!   "readOnlyAuto":false,"pins":null,
//!   "auth":{"kind":"anytype","package":"io.anytype.app","tier":"small"}}]}
//! ```
//!
//! A new server asks before every tool (Phase 4 W3 C1). `readOnlyAuto` is the server page's
//! "Allow read-only tools without asking": the tools the server marks read-only run without a
//! card while what the server reports still matches `pins`, the digests
//! ([`super::observe::tool_digest`], [`super::observe::instructions_digest`]) of what it
//! reported when the user turned it on. `auth` is tagged: `token`, `oauth` (the server signs in,
//! Phase 5; `clientId` is an optional pre-registered client id) or `anytype`, whose entry has a
//! `null` `url` (its address is the bridge's, known only at runtime). Version 4 added `oauth`;
//! versions 1 to 3 are refused.
//!
//! Outside the VFS, written only by trusted UI ([`crate::app::App::save_mcp_server`]) and by a
//! sign-in (Rust), exported and restored like `config/skills.json`. A server's token or sign-in
//! is not here: it is the secret [`secret_name`] in `keys/secrets.sealed`, which export leaves
//! out. A `token` `auth` says the server takes a token and in which header; a server whose
//! `auth` is set but whose secret is missing (after a restore, or a URL change) shows
//! `Token needed`. An `oauth` `auth` says only that the server signs in: its tokens and what the
//! sign-in found are the sealed `mcp_oauth` credential ([`super::oauth`]).
//!
//! Another `version` is refused with a "Clear storage" instruction (AGENTS.md, "Data compatibility").
//! Every change is written atomically (a synced temporary file renamed over the old one, then
//! the directory synced) before it takes effect in memory: a failed write changes nothing.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use reqwest::header::HeaderName;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

use crate::broker::capability::card_unsafe;
use crate::egress::{origin_of, AuthSlot, SecretBinding, FORBIDDEN_REQUEST_HEADERS};

/// The only `mcp.json` format this build reads and writes.
pub const CONFIG_VERSION: u32 = 4;
/// Most servers the store holds.
pub const MAX_MCP_SERVERS: usize = 16;
/// The file's name inside the config directory.
pub const CONFIG_FILE: &str = "mcp.json";
/// Largest `mcp.json` written, read, exported or restored: it is read whole into memory. A pin is
/// a tool name (at most 128 bytes) and 64 hex digits, so it holds from about 10,000 pinned tools
/// (longest names) to 25,000; a change that would pass it is refused ([`CONFIG_FULL`]).
pub const MAX_CONFIG_BYTES: usize = 2 * 1024 * 1024;
/// The refusal of a change that would take `mcp.json` past [`MAX_CONFIG_BYTES`].
const CONFIG_FULL: &str =
    "PiDroid can't save this: the MCP server settings would pass 2 MB, mostly \
    the record of tools allowed without asking. Nothing changed. To make room, turn off \"Allow \
    read-only tools without asking\" for a server with many tools.";
/// Longest server name.
const MAX_NAME_LEN: usize = 32;
/// Longest URL, in bytes.
const MAX_URL_BYTES: usize = 2048;
/// Longest description, in characters (upstream `MAX_SERVER_DESCRIPTION_CHARS`, pi-coding-agent
/// 1.8.0 `index.js` L79).
const MAX_DESCRIPTION_CHARS: usize = 250;
/// Longest token header name.
const MAX_HEADER_LEN: usize = 64;
/// Longest token, in bytes.
const MAX_TOKEN_BYTES: usize = 8 * 1024;
/// Longest pre-registered client id, in bytes (design D2).
const MAX_CLIENT_ID_BYTES: usize = 256;
/// The default token header, and the one that takes the `Bearer ` prefix.
pub const DEFAULT_HEADER: &str = "authorization";

/// The Copy table's save errors (plan 2e, "Copy (exact)").
const NAME_RULE: &str = "Name must be 1–32 letters, digits, - or _";
const URL_RULE: &str = "Enter an http or https URL";
const URL_TAKEN: &str = "Another server uses this URL";
const TOKEN_RULE: &str = "A token is sent only over https or to a server on your local network";
const DESCRIPTION_RULE: &str = "Description must be one line of at most 250 characters";
const ANYTYPE_URL_RULE: &str = "An Anytype server has no address";
const ANYTYPE_LOCAL_RULE: &str = "An Anytype server is not on your local network";
const ANYTYPE_ONE: &str = "Only one Anytype server can be added";
const PACKAGE_RULE: &str = "Not a valid Android package name";
const CLIENT_ID_RULE: &str = "Client ID must be at most 256 visible characters";
const SIGN_IN_URL_RULE: &str = "A server you sign in to needs an https URL";

/// The Anytype server's prefilled description (sent to the model in `mcp_servers`).
pub const ANYTYPE_DESCRIPTION: &str = "The user's Anytype notes. Handle numbers from find last only until the next find or reconnect; for changes pass the full object id.";
/// The package of the owner's Anytype build.
pub const ANYTYPE_DEFAULT_PACKAGE: &str = "io.anytype.app";
/// Longest Android package name, in bytes.
const MAX_PACKAGE_BYTES: usize = 255;

/// Why a server could not be saved, or the store not read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum McpError {
    /// A save the rules refuse; the text is the user's (plan 2e Copy, "Save errors").
    #[error("{0}")]
    Invalid(String),
    /// Another `mcp.json` format (AGENTS.md, "Data compatibility").
    #[error("mcp.json version {0} is not supported; clear PiDroid's storage (Android Settings → Apps → PiDroid → Storage & cache → Clear storage)")]
    Version(u32),
    /// The file could not be read or written, or is not one this build wrote.
    #[error("{0}")]
    Io(String),
}

/// How a server is reached with its credential.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "lowercase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum McpAuth {
    /// A token the user entered, sent in `header` after `prefix`.
    Token { header: String, prefix: String },
    /// The server signs in (Phase 5): its access token goes in `authorization` after `Bearer `.
    /// `client_id` is a client the user registered with the server's authorization server;
    /// `None`: PiDroid identifies itself (CIMD or DCR).
    #[serde(rename = "oauth")]
    OAuth { client_id: Option<String> },
    /// Anytype's local bridge: the app `package` and the tool `tier` of its MCP endpoint.
    Anytype { package: String, tier: AnytypeTier },
}

/// Which of Anytype's MCP endpoints a server uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnytypeTier {
    Small,
    Large,
    Full,
}

impl AnytypeTier {
    /// The endpoint's path on Anytype's server.
    pub fn path(self) -> &'static str {
        match self {
            Self::Small => "/mcp/small",
            Self::Large => "/mcp/large",
            Self::Full => "/mcp/full",
        }
    }

    /// The tier as `mcp.json` and the UI spell it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::Large => "large",
            Self::Full => "full",
        }
    }

    /// The tier named `name`.
    pub fn parse(name: &str) -> Option<Self> {
        [Self::Small, Self::Large, Self::Full]
            .into_iter()
            .find(|t| t.name() == name)
    }
}

impl McpAuth {
    /// The token auth for a token in `header` (`None`: [`DEFAULT_HEADER`]): the name lowercased,
    /// with the prefix `Bearer ` for `authorization` and none for any other header (plan 2e
    /// decision 1).
    pub fn for_header(header: Option<&str>) -> Self {
        let header = header
            .map(str::trim)
            .filter(|h| !h.is_empty())
            .unwrap_or(DEFAULT_HEADER)
            .to_ascii_lowercase();
        let prefix = if header == DEFAULT_HEADER {
            "Bearer "
        } else {
            ""
        };
        Self::Token {
            header,
            prefix: prefix.into(),
        }
    }

    /// The token header, for a `Token` auth.
    pub fn token_header(&self) -> Option<&str> {
        match self {
            Self::Token { header, .. } => Some(header),
            Self::OAuth { .. } | Self::Anytype { .. } => None,
        }
    }
}

/// Whether a save that changes a server's `auth` from `old` to `new` is an auth change
/// ([`SaveEffect::auth_changed`], plan P11): another kind (none counts as one), another client
/// id, or another Anytype package or tier. A token's header edit is not: the token is bound
/// again to the new header.
pub fn auth_changes(old: Option<&McpAuth>, new: Option<&McpAuth>) -> bool {
    match (old, new) {
        (Some(McpAuth::Token { .. }), Some(McpAuth::Token { .. })) => false,
        (old, new) => old != new,
    }
}

/// One configured MCP server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpServer {
    /// `^[A-Za-z0-9_-]{1,32}$`; fixed once added.
    pub name: String,
    /// An `http(s)` URL as `url::Url` writes it; `None` exactly for an Anytype server.
    pub url: Option<String>,
    /// One line for the agent; may be empty.
    pub description: String,
    pub on: bool,
    /// "On my local network": egress may reach this URL on a private address, and a token may
    /// go to it over plain `http`.
    pub local_network: bool,
    /// "Allow read-only tools without asking": the tools the server marks read-only run without
    /// a card while what it reports matches [`Self::pins`]. Off for a new server.
    pub read_only_auto: bool,
    /// The digests of what the server reported when [`Self::read_only_auto`] was turned on;
    /// `None` while it is off.
    pub pins: Option<McpPins>,
    /// `Some(Token)`: the server takes the token [`secret_name`] in this header.
    /// `Some(OAuth)`: the server signs in; [`secret_name`] holds the `mcp_oauth` credential.
    /// `Some(Anytype)`: the Anytype bridge. `None`: no credential.
    pub auth: Option<McpAuth>,
}

/// What a server reported when the user allowed its read-only tools: each tool's
/// [`super::observe::tool_digest`] by name, and the
/// [`super::observe::instructions_digest`] of its instructions (`None`: it sent none). Stored
/// as lowercase hex.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct McpPins {
    pub tools: BTreeMap<String, [u8; 32]>,
    pub instructions: Option<[u8; 32]>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredPins {
    tools: BTreeMap<String, String>,
    instructions: Option<String>,
}

impl McpPins {
    /// A digest of these pins (lowercase hex): what the server page shows with the observed tools
    /// ([`crate::ui::api::UiMcpServer::shown`]) and sends back with "Allow read-only tools
    /// without asking", so the pins taken are the ones the page showed (final review m1).
    pub fn digest(&self) -> String {
        use sha2::{Digest, Sha256};
        let json = serde_json::to_vec(self).expect("pins serialize");
        crate::skills::hex(&Sha256::digest(&json))
    }
}

impl Serialize for McpPins {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let hex = crate::skills::hex;
        StoredPins {
            tools: self
                .tools
                .iter()
                .map(|(k, v)| (k.clone(), hex(v)))
                .collect(),
            instructions: self.instructions.as_ref().map(|d| hex(d)),
        }
        .serialize(s)
    }
}

impl<'de> Deserialize<'de> for McpPins {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let stored = StoredPins::deserialize(d)?;
        let unhex = |h: &str| {
            crate::skills::unhex(h)
                .ok_or_else(|| serde::de::Error::custom("a pin is not 64 lowercase hex digits"))
        };
        let mut tools = BTreeMap::new();
        for (k, v) in stored.tools {
            tools.insert(k, unhex(&v)?);
        }
        let instructions = stored.instructions.as_deref().map(unhex).transpose()?;
        Ok(Self {
            tools,
            instructions,
        })
    }
}

/// What a [`McpStore::save`] changed that the caller acts on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SaveEffect {
    /// An existing server's URL changed: its grants, read-only set and token go (decision 12).
    pub url_changed: bool,
    /// An existing server's `auth` was cleared: its token goes.
    pub removed_auth: bool,
    /// An existing server's auth kind, client id, or Anytype `package` or `tier` changed
    /// ([`auth_changes`]): another account, install or tool set, so the save is fresh like a URL
    /// change, and its credential goes (plan P11). A token's header edit is not one.
    pub auth_changed: bool,
}

/// A save [`McpStore::prepare`] checked, written by [`McpStore::commit_prepared`].
#[derive(Debug, Clone)]
pub struct PreparedSave {
    /// The server as it will be stored (URL normalized, description trimmed).
    pub server: McpServer,
    pub effect: SaveEffect,
    next: Vec<McpServer>,
}

/// The secret that holds server `server`'s token.
pub fn secret_name(server: &str) -> String {
    format!("mcp-{server}")
}

/// Where server `s`'s token may go: the origin of its URL, in its auth header. A token is an
/// `api_key` in the header the user chose; a sign-in is an `mcp_oauth` credential in
/// `authorization` after `Bearer ` (the MCP authorization spec's only header). `None` when it
/// takes no token (an Anytype server's binding is made by its link).
pub fn binding(s: &McpServer) -> Option<SecretBinding> {
    let (header, prefix, method) = match s.auth.as_ref()? {
        McpAuth::Token { header, prefix } => (header.clone(), prefix.clone(), "api_key"),
        McpAuth::OAuth { .. } => (
            DEFAULT_HEADER.to_owned(),
            "Bearer ".to_owned(),
            super::oauth::MCP_OAUTH_METHOD,
        ),
        McpAuth::Anytype { .. } => return None,
    };
    let origin = origin_of(&Url::parse(s.url.as_deref()?).ok()?)?;
    Some(SecretBinding {
        name: secret_name(&s.name),
        origins: vec![origin],
        auths: vec![AuthSlot {
            user: None,
            header,
            prefix,
        }],
        method: method.into(),
    })
}

/// Refuses a token that is too long or not visible ASCII. The message never contains it.
pub fn check_token(token: &str) -> Result<(), McpError> {
    if token.is_empty()
        || token.len() > MAX_TOKEN_BYTES
        || !token.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err(McpError::Invalid(
            "The token must be at most 8 KiB of visible ASCII characters".into(),
        ));
    }
    Ok(())
}

/// The servers in `<config>/mcp.json`.
#[derive(Debug)]
pub struct McpStore {
    path: PathBuf,
    servers: Vec<McpServer>,
}

impl McpStore {
    /// Reads `<config_dir>/mcp.json` (no servers when absent). Another version is
    /// [`McpError::Version`]; anything malformed [`McpError::Io`].
    pub fn open(config_dir: &Path) -> Result<Self, McpError> {
        let path = config_dir.join(CONFIG_FILE);
        let servers = match std::fs::File::open(&path) {
            Ok(f) => {
                let mut bytes = Vec::new();
                f.take(MAX_CONFIG_BYTES as u64 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|e| McpError::Io(format!("mcp.json: {e}")))?;
                parse(&bytes)?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(McpError::Io(format!("mcp.json: {e}"))),
        };
        Ok(Self { path, servers })
    }

    /// The servers, in the order they were added.
    pub fn servers(&self) -> Vec<McpServer> {
        self.servers.clone()
    }

    /// The `(origin, "MCP server <name>")` of every server with a URL, as the model providers'
    /// saves compare them.
    pub fn origins(&self) -> Vec<(String, String)> {
        self.servers
            .iter()
            .filter_map(|s| {
                let origin = origin_of(&Url::parse(s.url.as_deref()?).ok()?)?;
                Some((origin, format!("MCP server {}", s.name)))
            })
            .collect()
    }

    /// Server `name`, if configured.
    pub fn get(&self, name: &str) -> Option<&McpServer> {
        self.servers.iter().find(|s| s.name == name)
    }

    /// Adds server `s` (`original` is `None`) or replaces server `original`, whose name `s`
    /// must keep. The URL is stored normalized and the description trimmed. No provider's
    /// origin is checked here: [`crate::app::App::save_mcp_server`] goes through
    /// [`Self::prepare`] with them.
    pub fn save(&mut self, s: McpServer, original: Option<&str>) -> Result<SaveEffect, McpError> {
        let prepared = self.prepare(s, original, &[])?;
        let effect = prepared.effect;
        self.commit_prepared(prepared)?;
        Ok(effect)
    }

    /// Checks a [`Self::save`] of `s` without writing anything: the server as it would be
    /// stored and what the save changes, so the caller can act on it before the store does.
    /// `taken` holds the `(origin, owner name)` of every model provider: a server on one of
    /// those origins is refused (Phase 2i Q5: a provider and an MCP server never share an origin).
    pub fn prepare(
        &self,
        s: McpServer,
        original: Option<&str>,
        taken: &[(String, String)],
    ) -> Result<PreparedSave, McpError> {
        let s = check(&self.servers, s, original, taken)?;
        let mut next = self.servers.clone();
        let effect = match original.and_then(|o| next.iter().position(|x| x.name == o)) {
            Some(i) => {
                let old = std::mem::replace(&mut next[i], s.clone());
                SaveEffect {
                    url_changed: old.url != next[i].url,
                    removed_auth: old.auth.is_some() && next[i].auth.is_none(),
                    auth_changed: auth_changes(old.auth.as_ref(), next[i].auth.as_ref()),
                }
            }
            None => {
                next.push(s.clone());
                SaveEffect::default()
            }
        };
        Ok(PreparedSave {
            server: s,
            effect,
            next,
        })
    }

    /// Writes the save [`Self::prepare`] checked.
    pub fn commit_prepared(&mut self, prepared: PreparedSave) -> Result<(), McpError> {
        self.commit(prepared.next)
    }

    /// Sets server `name`'s read-only auto-allow: `Some(pins)` turns it on pinned to `pins`,
    /// `None` turns it off and clears the pins. Written atomically.
    pub fn set_read_only_auto(
        &mut self,
        name: &str,
        pins: Option<McpPins>,
    ) -> Result<(), McpError> {
        let mut next = self.servers.clone();
        let s = next
            .iter_mut()
            .find(|s| s.name == name)
            .ok_or_else(|| McpError::Invalid(format!("No server is named {}", shown(name))))?;
        s.read_only_auto = pins.is_some();
        s.pins = pins;
        self.commit(next)
    }

    /// A sign-in to server `name` was stored (Phase 5 design "The sign-in session" 5): an
    /// `auth: null` server now signs in (`oauth`, no client id). Nothing else changes, and it is
    /// not a save: no [`SaveEffect`], so the grants and the read-only opt-in stay (preflight F6,
    /// D17). Written atomically only when `auth` was `null`; `false` when nothing changed.
    pub fn sign_in_stored(&mut self, name: &str) -> Result<bool, McpError> {
        let mut next = self.servers.clone();
        let s = next
            .iter_mut()
            .find(|s| s.name == name)
            .ok_or_else(|| McpError::Invalid(format!("No server is named {}", shown(name))))?;
        if s.auth.is_some() {
            return Ok(false);
        }
        s.auth = Some(McpAuth::OAuth { client_id: None });
        // The rules hold for the server as it is now stored (an https URL).
        let checked = check(&self.servers, s.clone(), Some(name), &[])?;
        *s = checked;
        self.commit(next)?;
        Ok(true)
    }

    /// Removes server `name` and returns it.
    pub fn remove(&mut self, name: &str) -> Result<McpServer, McpError> {
        let i = self
            .servers
            .iter()
            .position(|s| s.name == name)
            .ok_or_else(|| McpError::Invalid(format!("No server is named {}", shown(name))))?;
        let mut next = self.servers.clone();
        let gone = next.remove(i);
        self.commit(next)?;
        Ok(gone)
    }

    fn commit(&mut self, next: Vec<McpServer>) -> Result<(), McpError> {
        let bytes = serialize(&next);
        if bytes.len() > MAX_CONFIG_BYTES {
            return Err(McpError::Invalid(CONFIG_FULL.into()));
        }
        let io = |e: std::io::Error| McpError::Io(format!("mcp.json: {e}"));
        let dir = self.path.parent().expect("mcp.json has a directory");
        std::fs::create_dir_all(dir).map_err(io)?;
        let mut tmp = tempfile::Builder::new()
            .prefix(".mcp-")
            .tempfile_in(dir)
            .map_err(io)?;
        tmp.write_all(&bytes).map_err(io)?;
        tmp.as_file().sync_all().map_err(io)?;
        tmp.persist(&self.path).map_err(|e| io(e.error))?;
        crate::datadir::sync_dir(dir).map_err(io)?;
        self.servers = next;
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    version: u32,
    servers: Vec<McpServer>,
}

fn serialize(servers: &[McpServer]) -> Vec<u8> {
    serde_json::to_vec(&Stored {
        version: CONFIG_VERSION,
        servers: servers.to_vec(),
    })
    .expect("the store serializes")
}

/// Checks an `mcp.json`'s bytes as [`McpStore::open`] would (a restore checks the archive's).
pub(crate) fn check_config(bytes: &[u8]) -> Result<(), McpError> {
    parse(bytes).map(|_| ())
}

/// Parses an `mcp.json`, checking the version first, then every server against the save rules.
fn parse(bytes: &[u8]) -> Result<Vec<McpServer>, McpError> {
    let corrupt = |why: String| {
        McpError::Io(format!(
            "mcp.json is unreadable ({why}); clear PiDroid's storage (Android Settings → Apps → PiDroid → Storage & cache → Clear storage)"
        ))
    };
    if bytes.len() > MAX_CONFIG_BYTES {
        return Err(corrupt(format!("over {MAX_CONFIG_BYTES} bytes")));
    }
    let v: Value = serde_json::from_slice(bytes).map_err(|e| corrupt(e.to_string()))?;
    match v.get("version").and_then(Value::as_u64) {
        Some(n) if n == u64::from(CONFIG_VERSION) => {}
        Some(n) => return Err(McpError::Version(u32::try_from(n).unwrap_or(u32::MAX))),
        None => return Err(corrupt("no version".into())),
    }
    let stored: Stored = serde_json::from_value(v).map_err(|e| corrupt(e.to_string()))?;
    let mut out: Vec<McpServer> = Vec::new();
    for s in stored.servers {
        let checked = check(&out, s.clone(), None, &[]).map_err(|e| corrupt(e.to_string()))?;
        if checked != s {
            return Err(corrupt(format!(
                "server {} is not stored normalized",
                shown(&s.name)
            )));
        }
        out.push(checked);
    }
    Ok(out)
}

/// `s` checked against the save rules, the other servers (all of `servers` but `original`) and
/// the providers' origins `taken`, normalized: the URL as `url::Url` writes it, the description
/// trimmed.
fn check(
    servers: &[McpServer],
    mut s: McpServer,
    original: Option<&str>,
    taken: &[(String, String)],
) -> Result<McpServer, McpError> {
    let invalid = |m: String| Err(McpError::Invalid(m));
    if !valid_name(&s.name) {
        return invalid(NAME_RULE.into());
    }
    if let Some(o) = original {
        if !servers.iter().any(|x| x.name == o) {
            return invalid(format!("No server is named {}", shown(o)));
        }
        if o != s.name {
            return invalid("A server's name cannot be changed; delete it and add it again".into());
        }
    }
    s.description = s.description.trim().to_owned();
    if s.description.chars().count() > MAX_DESCRIPTION_CHARS
        || s.description.chars().any(card_unsafe)
    {
        return invalid(DESCRIPTION_RULE.into());
    }
    if s.read_only_auto != s.pins.is_some() {
        return invalid("A server's read-only pins do not match its setting".into());
    }
    let anytype = matches!(s.auth, Some(McpAuth::Anytype { .. }));
    let url = if anytype {
        if s.url.is_some() {
            return invalid(ANYTYPE_URL_RULE.into());
        }
        if s.local_network {
            return invalid(ANYTYPE_LOCAL_RULE.into());
        }
        None
    } else {
        let url = s
            .url
            .as_deref()
            .and_then(normalized_url)
            .ok_or_else(|| McpError::Invalid(URL_RULE.into()))?;
        s.url = Some(url.as_str().to_owned());
        Some(url)
    };
    match (&s.auth, &url) {
        (Some(McpAuth::Token { header, prefix }), Some(url)) => {
            if McpAuth::for_header(Some(header))
                != (McpAuth::Token {
                    header: header.clone(),
                    prefix: prefix.clone(),
                })
                || !valid_header(header)
            {
                return invalid("The token header must be a header name PiDroid can send".into());
            }
            if url.scheme() != "https" && !s.local_network {
                return invalid(TOKEN_RULE.into());
            }
        }
        (Some(McpAuth::OAuth { client_id }), Some(url)) => {
            if client_id.as_deref().is_some_and(|c| !valid_client_id(c)) {
                return invalid(CLIENT_ID_RULE.into());
            }
            // Discovery and the sign-in reach only https (D9), and the credential store takes a
            // sign-in only for an https (or loopback) origin: "On my local network" does not
            // lift it, as it does for a token.
            if url.scheme() != "https" {
                return invalid(SIGN_IN_URL_RULE.into());
            }
        }
        (Some(McpAuth::Anytype { package, .. }), _) if !valid_package(package) => {
            return invalid(PACKAGE_RULE.into());
        }
        _ => {}
    }
    let others = || servers.iter().filter(|x| Some(x.name.as_str()) != original);
    if let Some(x) = others().find(|x| x.name == s.name) {
        return invalid(format!("Another server is named {}", x.name));
    }
    if let Some(x) = others().find(|x| tool_prefix(&x.name) == tool_prefix(&s.name)) {
        return invalid(format!(
            "{} and {} would share tool names; rename one",
            s.name, x.name
        ));
    }
    if anytype && others().any(|x| matches!(x.auth, Some(McpAuth::Anytype { .. }))) {
        return invalid(ANYTYPE_ONE.into());
    }
    if let Some(url) = &url {
        if others().any(|x| x.url == s.url) {
            return invalid(URL_TAKEN.into());
        }
        let origin = origin_of(url);
        if let Some((_, owner)) = taken.iter().find(|(o, _)| Some(o) == origin.as_ref()) {
            return invalid(crate::providers::custom::taken_text(owner));
        }
    }
    if original.is_none() && servers.len() >= MAX_MCP_SERVERS {
        return invalid(format!("At most {MAX_MCP_SERVERS} servers"));
    }
    Ok(s)
}

/// `^[A-Za-z0-9_-]{1,32}$`.
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_LEN
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// A valid Android application id: at least two dot-separated segments, each starting with a
/// letter and holding only letters, digits and `_`, at most 255 bytes.
pub(crate) fn valid_package(p: &str) -> bool {
    p.len() <= MAX_PACKAGE_BYTES
        && p.split('.').count() >= 2
        && p.split('.').all(|seg| {
            seg.bytes().next().is_some_and(|b| b.is_ascii_alphabetic())
                && seg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
}

/// A pre-registered client id: 1 to 256 visible ASCII characters.
pub(crate) fn valid_client_id(c: &str) -> bool {
    !c.is_empty() && c.len() <= MAX_CLIENT_ID_BYTES && c.bytes().all(|b| b.is_ascii_graphic())
}

/// The name as its tools are namespaced (`mcp__<name>` with `-`→`_`, pi-coding-agent 1.8.0
/// `config.js` L87): two servers equal here would share tool names.
fn tool_prefix(name: &str) -> String {
    name.replace('-', "_")
}

/// `raw` parsed as an `http(s)` URL with a host, no userinfo or fragment, at most 2048 bytes
/// before and after normalizing. Also a custom provider's base URL rule
/// ([`crate::providers::custom::normalize_base_url`]), which adds its own checks.
pub(crate) fn normalized_url(raw: &str) -> Option<Url> {
    let raw = raw.trim();
    if raw.len() > MAX_URL_BYTES {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    let ok = matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some_and(|h| !h.is_empty())
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && url.as_str().len() <= MAX_URL_BYTES;
    ok.then_some(url)
}

/// A lowercase header name egress sends as given (not one of its forbidden request headers).
fn valid_header(h: &str) -> bool {
    h.len() <= MAX_HEADER_LEN
        && HeaderName::from_bytes(h.as_bytes()).is_ok_and(|n| n.as_str() == h)
        && !FORBIDDEN_REQUEST_HEADERS
            .iter()
            .any(|f| h.eq_ignore_ascii_case(f))
}

/// `s` cut to 32 characters with card-unsafe characters replaced, for naming an unchecked name
/// in an error.
pub(crate) fn shown(s: &str) -> String {
    s.chars()
        .take(MAX_NAME_LEN)
        .map(|c| if card_unsafe(c) { '\u{FFFD}' } else { c })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auth_for_header() {
        assert_eq!(
            McpAuth::for_header(None),
            McpAuth::Token {
                header: "authorization".into(),
                prefix: "Bearer ".into()
            }
        );
        assert_eq!(
            McpAuth::for_header(Some(" X-Api-Key ")),
            McpAuth::Token {
                header: "x-api-key".into(),
                prefix: String::new()
            }
        );
    }

    #[test]
    fn headers_and_tokens() {
        assert!(valid_header("x-api-key"));
        assert!(!valid_header("host"));
        assert!(!valid_header("proxy-authorization"));
        assert!(!valid_header("a b"));
        assert!(check_token("t").is_ok());
        assert!(check_token("").is_err());
        assert!(check_token("a b").is_err());
        assert!(check_token(&"x".repeat(MAX_TOKEN_BYTES + 1)).is_err());
    }
}
