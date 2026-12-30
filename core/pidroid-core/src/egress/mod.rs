//! Grant-checked HTTP egress for the agent runtime's `fetch`.
//!
//! Rust is the only security boundary: JS hands over a request, and Rust checks the origin
//! with the capability broker, applies the secret placeholder rule ([`secrets`]), follows
//! redirects itself (re-checking both on every hop) and streams the body back. Secret values
//! are never written into a response by egress, but responses are passed to JS as received.
//!
//! **Each hop**, in order: the placeholder rule (refused before any grant is checked), then the
//! origin rule. A secret needs no grant of its own: where its value may go is its binding's
//! origins, checked by the placeholder rule (Phase 6a).
//!
//! **The origin rule** (spec §7.3, plan 2g, Phase 2i). A hop names its provider `P` by the key
//! it carries, else by its tag ([`PROVIDER_TAG`]); it is never attributed by its address, since
//! several providers' routes may share an origin. A hop is reachable when either:
//! - it is unpinned, names `P`, and matches one of `P`'s current model routes
//!   ([`routes::choose_route`]; [`routes::ModelRoute::matches`]: the route's origin, a method
//!   and path it allows, no encoded `.`, `/` or `\` under a prefix), and `model:<P>` is allowed
//!   (checked first, so model requests never ask for `net:`); or
//! - it names no provider and `net:<origin>` with the hop's `{method, url}` is authorized. A
//!   request to a route's origin outside every route goes this way too.
//!
//! A hop that names `P` but is on none of `P`'s routes (pinned hops included), or that names no
//! provider but matches some route, is refused `CapabilityDenied` and audited as a refused tag
//! header, whatever `net:` allows. So is a hop on `P`'s route that names `P` by its tag alone,
//! with no key, while `P` has a saved key or sign-in (Phase 4 Task 9, preflight F3(c);
//! `Egress::claimed_route`): only `P`'s own credential names a bound provider. A hop on `P`'s
//! route that carries `P`'s key is refused too when it also carries any other credential: a
//! header named as one of `P`'s binding slots or `authorization`, `proxy-authorization`,
//! `x-api-key`, `api-key`, `x-goog-api-key` or `cookie` (any case) whose value is not `P`'s own
//! key, a second header of such a name, or a `key`, `api_key` or `access_token` query parameter
//! (fix round 1). So a script cannot put a credential of its own (another account) on a bound
//! provider's route, alone or beside `P`'s key; a credential under some other name is not
//! recognised. A provider with no binding (a keyless custom provider) is still named by its tag
//! alone, its route reachable with no card: the accepted residual, which reaches only that
//! provider.
//!
//! **A provider's key goes only on its route.** The placeholder of a binding marked
//! `provider = Some(p)` is refused (`PlaceholderMisuse`, before any grant is checked) on a hop
//! that matches none of `p`'s routes, pinned hops included, whatever `net:` allows; a key
//! substituted on an earlier hop is dropped from a redirect hop that leaves `p`'s routes.
//!
//! Otherwise the hop is refused `CapabilityRequired` or `CapabilityDenied` before any byte is
//! sent. `OriginNotAllowed` is left for non-http(s) schemes.
//!
//! **Secrets and routes** are read through shared handles ([`EgressSecrets`],
//! [`EgressRoutes`]) on every hop, so a removed or narrowed secret stops being substituted, and
//! a removed route stops opening its reach and being metered, from the next hop on. A fetch
//! already past a hop may finish with the old value.
//!
//! **Leases** (ruling O9). `fetch_open` may name the tool call it belongs to with `call` (the
//! lease token [`Broker::gate`] minted for it; a task id names nothing); every hop is then
//! authorized for that call, so a lease of the call covers each hop it matches, of every fetch
//! of the call. The shim's `fetch` names the call by the request's `signal` (plan 2c Task 5,
//! owner answer 8): the signal of a tool call's `Context`, or one `AbortSignal.any` derived from
//! exactly one call's. A fetch without it names none.
//!
//! **Asking** (plan 2c, owner answer 4). Every check of a hop (`/net`, `/model`) goes through
//! [`Broker::ask`]: for a fetch that names a live tool
//! call, a check that needs the user files the call's approval card for exactly that request and
//! the hop waits for the answer (Allow proceeds, Deny fails `CapabilityDenied`). `fetch_abort` of
//! the fetch's `requestId` ends the wait (`Aborted`) and cancels the card, as any aborted host
//! call's; while the runtime closes the card stays pending for a rerun of the call. A fetch that
//! names no call gets no card: it is refused as before, with a notice, and its
//! `CapabilityRequired` text ends with [`NO_CALL_HINT`].
//!
//! **Redirect hops** (`fetch_open`'s `redirect`):
//! - `follow` (the default): Rust follows them. The [`Authorized`] values of one `fetch_open`
//!   stay in that call, on the Rust side. A hop is first checked with [`Broker::covered_by`]
//!   against them, so a grant covers every hop of the fetch it authorized even if it expires
//!   meanwhile; any other hop (a new origin, or a use the grant does not cover) is authorized
//!   afresh, and asks. An exact grant on a page's path covers only that one URL, so
//!   it never covers a redirect hop to another URL: such a hop asks on its own card.
//!
//!   For a fetch that names a live call, a hop from another origin whose host resolves only to
//!   blocked addresses ([`is_blocked`]) is pinned to the first of them inside the loop and asked
//!   on a local-network card (page Once or Deny only), which stores the pinned address; once
//!   allowed, it connects to exactly that address, past the SSRF filter, never resolving the name
//!   again. A same-origin hop inside a pinned device keeps the pin and follows the normal rules
//!   (owner ruling, 2026-12-02). A hop whose approval already stores a pin (a rerun after a
//!   restart) connects to the stored address, never a fresh DNS answer.
//! - `manual` (the Fetch standard's): the first response is returned, and a 3xx's `Location`
//!   is checked as a hop target and made absolute (`manual_location`): ASCII, the placeholder
//!   rule, http(s). Nothing is resolved or pinned: a fetch of it is an ordinary new request,
//!   authorized and SSRF-filtered as every request. Direct requests are never pinned: a
//!   hostname that resolves to a blocked address is refused at connect, and an IP-literal
//!   origin in a blocked range is connected to once its own `net:` rule allows it (an
//!   ordinary page card, with no local-network sentence). So an extension that follows a
//!   `manual` redirect to a private literal itself gets that ordinary card, not the
//!   local-network one a `follow` hop gets.
//!
//! Host functions (see [`Egress::host_fns`]):
//!
//! | Function | Arguments | Result |
//! |---|---|---|
//! | `fetch_open` | `{method, url, headers: [[name, value]], body: {$buf} \| {stream: true} \| null, requestId, call?}` | `{id, status, statusText, url, headers: [[name, value]]}` |
//! | `fetch_write` | `{requestId, done, data: {$buf} \| null}` | `{open}` |
//! | `fetch_read` | `{id}` | `{done, chunk: {$buf} \| null}` |
//! | `fetch_abort` | `{id}` or `{requestId}` | `{}` |
//!
//! Bodies are attached buffers: a whole request body is one buffer of at most
//! [`MAX_CALL_BYTES`](crate::runtime::MAX_CALL_BYTES) (the bridge refuses more), and each
//! response chunk is one buffer. `fetch_read` and `fetch_abort` refuse a request with buffers.
//!
//! **Streamed request bodies** ([`upload`]). With `body: {stream: true}` the body comes from
//! `fetch_write`, at most 1 MiB a call, while `fetch_open` waits. A call settles when the connection has taken
//! its chunk, so the sender follows the network and at most two chunks are in memory; nothing is taken before
//! the hop is authorized and connected, and a call without bytes settles then. `open` is `false` once no more is
//! wanted. Each chunk is searched for placeholders before it is sent. Such a body is sent once: any
//! redirect but a 303 after it is a `Network` error, as in the Fetch standard, and a hop whose body must be read
//! before it goes (an MCP server's origin, Anytype) refuses it. An answer that is not 2xx ends the upload; a 2xx
//! one is given once the body was sent, since some servers send its head first.
//!
//! **Silence.** A hop fails when nothing moves for [`EgressConfig::header_timeout`]: the connection takes no more
//! of the body, or the response's head does not come after it. How long the body takes in all has no limit.
//!
//! `requestId` is a JS-made UUID: aborting it before the response headers arrive cancels the
//! request in flight. Every hop's connect address goes through the SSRF filter ([`ssrf`]).
//!
//! **The model budget** ([`ModelBudget`]). Every hop to the origin of a current model route,
//! whatever its method and path (on the route or not, keyed or not), is admitted by the budget
//! just before it is sent (after every policy check), with its request body bytes; a refusal
//! is `BudgetExceeded` and nothing is sent. The response bytes of such a hop are counted as
//! `fetch_read` returns them.
//!
//! Each hop sent is audited as `Egress`; placeholder refusals and SSRF blocks are audited as
//! `PlaceholderRefused` and `SsrfBlocked` (see [`AuditKind`]).
//!
//! **MCP endpoints** ([`mcp`], plan 2e decisions 2, 3 and 11). A hop whose URL is exactly a
//! configured MCP server's ([`EgressConfig::mcp`]), while it is on, skips the origin rule: only
//! allowlisted JSON-RPC methods are sent, and each `tools/call` is authorized as
//! `call /mcp/<server>/<tool>` with its real arguments, for the fetch's tool call as any check
//! is. The placeholder rule applies as for any hop. A server marked "On
//! my local network" lifts the SSRF filter for that URL's connect only. Any other hop to a
//! configured server's origin (another path or query, a server that is off, a pinned redirect
//! hop) is an ordinary hop whose JSON body is also checked, its `tools/call` asked as on the
//! endpoint. A model route marked "On my local network" lifts the SSRF filter in the same way,
//! for the connect of a hop matching that route only. A server's token (the secret
//! `mcp-<name>`) is substituted only on an unpinned hop to that exact endpoint URL while the
//! server is on, and dropped on any later hop elsewhere. Every 2xx answer from an endpoint is
//! also read as JS reads it ([`mcp::BodyWatch`]): the `tools/list` and handshake answers, so
//! the read-only tools the user allowed run without asking while they match their pins, and
//! any response delivered elsewhere.
//!
//! **Anytype** (Anytype phase, `DESIGN` "Egress: exactly one loopback URL"; [`EgressConfig::anytype`]).
//! While the Anytype link is `Ready`, its endpoint `http://127.0.0.1:<port>/mcp/<tier>` is an MCP
//! endpoint like any other (its body checked, `tools/call` asked as `mcp:`), with these
//! differences:
//! - Every other hop that would reach that socket (another path, tier or query, a trailing `/`,
//!   `localhost`, another loopback or the unspecified address, or another scheme on that port,
//!   a pinned or redirect hop, even onto the endpoint URL; [`crate::mcp::reaches_socket`]) is
//!   refused `CapabilityDenied` "PiDroid reaches Anytype only through its MCP connection",
//!   with no card and no notice, before any placeholder is substituted, and audited as a refused
//!   `net:` use. So is a hop to the link's last address while it is not `Ready`, with the "Anytype
//!   is not connected" text. Other loopback ports are unchanged.
//! - An endpoint hop drops any JS-supplied `origin` and `referer` header, and connects through a
//!   client built for exactly the endpoint's socket address ([`Inner::anytype_client`]: no proxy,
//!   no SSRF resolver, no redirects), never the LAN client.
//! - An `initialize` to it first awaits the link's port check ([`AnytypeLink::check_port`]).
//! - A 3xx from it is refused `McpRefused` and not followed, in either redirect mode.
//! - A 401 from it, or a refused or reset connection, tells the link ([`AnytypeLink::hop_failed`],
//!   for the ticket the hop was readied under) before the head is returned to JS: the key is
//!   dropped and the link reconnects.
//!
//! An `Http` server that would reach the live Anytype socket is treated as off meanwhile
//! ([`crate::mcp::McpState::in_use_by_anytype`]).
//!
//! **Sign-in listeners.** While a sign-in runs, every hop that would reach its loopback
//! listener ([`crate::signin::listener::open_ports`], any spelling of the socket as for
//! Anytype's, pinned or not, whatever `net:` allows) is refused `CapabilityDenied`
//! [`SIGN_IN_UNREACHABLE`] with no card, before any placeholder is substituted, and audited as
//! a refused `net:` use: only the user's browser may reach it, and each request it receives
//! counts toward the listener's cap, which ends the sign-in.
//!
//! **Residual risk: responses are not scrubbed.** An origin a secret is bound to that reflects
//! the key (in a body, header, redirect URL or error text) hands it to JS. Bind secrets only to
//! origins trusted not to reflect them (owner decision 2026-11-26).
//!
//! All network I/O runs on the egress's own tokio runtime thread, so connections and the
//! pool do not depend on (or stall) the JS actor's runtime.

pub mod auth_http;
pub mod mcp;
pub mod routes;
mod secrets;
mod ssrf;
mod upload;

use std::collections::HashMap;
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use futures::FutureExt;
use reqwest::header::{HeaderName, HeaderValue, LOCATION};
use reqwest::{Method, StatusCode};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::Digest as _;
use tokio::sync::{oneshot, watch};
use url::Url;
use zeroize::{Zeroize, Zeroizing};

use secrets::Claim;
pub use secrets::{
    check_and_substitute, key_note_names, keys_note, AuthSlot, PreparedHeader, PreparedRequest,
    SecretBinding, BASIC_PREFIX, MAX_AUTH_SLOTS, PLACEHOLDER_MARKER,
};
pub(crate) use secrets::{token_kind, TokenKind};
pub use ssrf::{is_blocked, SsrfBlockedError};

use crate::anytype::{AnytypeLink, HopFailure};
use crate::boundary::Bufs;
use crate::broker::{Authorized, Broker, CapabilityError, CardExtras, HopPin, Request};
use crate::gateway::ModelBudget;
use crate::host_args::{self, lenient};
use crate::mcp::{Endpoint, EndpointKind, McpState};
use crate::policy::{AuditEvent, AuditKind, AuditSink};
use crate::runtime::{refuse_bufs, HostFn, Message};
use mcp::{BodyWatch, McpHop};
use routes::{EgressRoutes, ModelRoute};
use upload::{Clock, Upload};

/// The request header that names the provider a model request is for (Phase 2i): JS puts it on every custom
/// model's requests (`runtime-js/src/providers.ts` `PROVIDER_TAG`) and Rust's own model fetch sends it too.
pub const PROVIDER_TAG: &str = "x-pidroid-provider";
/// Most redirects followed for one `fetch`.
const MAX_REDIRECTS: usize = 10;
/// The refusal of a hop to the live Anytype socket off its endpoint URL (Copy, Decision 11).
pub const ANYTYPE_OFF_ENDPOINT: &str = "PiDroid reaches Anytype only through its MCP connection";
/// The refusal of a hop that would reach the loopback listener of a sign-in in progress (Copy):
/// only the user's browser may reach it ([`crate::signin::listener::open_ports`]).
pub const SIGN_IN_UNREACHABLE: &str =
    "This address is PiDroid's own sign-in page while a sign-in runs; only your browser may open it";
/// The refusal of a 3xx from the Anytype endpoint (Copy).
pub const ANYTYPE_REDIRECT: &str = "Anytype redirected an MCP request; PiDroid does not follow it";
/// The refusal of a streamed body to a configured MCP server's origin (Copy).
const STREAMED: &str =
    "PiDroid reads what it sends to an MCP server first, so the request body cannot be a stream";
/// Most Anytype endpoint clients kept ([`Inner::anytype_client`]); the cache starts again past it.
const MAX_ANYTYPE_CLIENTS: usize = 4;
/// Added to a `CapabilityRequired` refusal of a fetch that names no live tool call (owner
/// answer 8): such a request gets no card, only an Inbox notice.
pub const NO_CALL_HINT: &str = " (the request names no tool call, so PiDroid could not ask \
    the user; inside a tool, pass the call's signal: fetch(url, { signal: context.abortSignal }))";
/// Request headers Rust controls itself; JS-supplied ones are dropped (fetch's forbidden
/// request headers that matter for the wire format and routing). `accept-encoding` is among
/// them because the client does not decompress, so JS must never ask for an encoding.
pub(crate) const FORBIDDEN_REQUEST_HEADERS: &[&str] = &[
    "host",
    "accept-encoding",
    "content-length",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "upgrade",
    "te",
    "trailer",
    "expect",
    "proxy-authorization",
    "proxy-connection",
];
/// Headers describing a request body, dropped when a redirect drops the body.
const BODY_HEADERS: &[&str] = &[
    "content-type",
    "content-encoding",
    "content-language",
    "content-location",
];

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EgressError {
    #[error("OriginNotAllowed: {0}")]
    OriginNotAllowed(String),
    /// A placeholder outside its one allowed place; `place` says where it was found.
    #[error("PlaceholderMisuse: {detail}")]
    PlaceholderMisuse { place: String, detail: String },
    #[error("Network: {0}")]
    Network(String),
    #[error("BadHandle: {0}")]
    BadHandle(String),
    #[error("Aborted: {0}")]
    Aborted(String),
    #[error("SsrfBlocked: {host} -> {ip}")]
    SsrfBlocked { host: String, ip: IpAddr },
    /// `"<capability> <params>"`: no grant allows this use yet.
    #[error("CapabilityRequired: {0}")]
    CapabilityRequired(String),
    #[error("CapabilityDenied: {0}")]
    CapabilityDenied(String),
    /// The policy database failed while a request was being checked. The request is refused
    /// (fail closed), but this is no permission decision.
    #[error("Storage: {0}")]
    Storage(String),
    /// The model budget refused a request to a provider origin.
    #[error("BudgetExceeded: {0}")]
    BudgetExceeded(String),
    /// A request to an MCP endpoint that PiDroid does not send ([`mcp::classify`]).
    #[error("McpRefused: {0}")]
    McpRefused(String),
    /// A sign-in's refresh was refused for good (C5): the user signs in again. Holds the whole
    /// Copy text ([`EgressError::sign_in_expired`]).
    #[error("sign_in_expired: {0}")]
    SignInExpired(String),
    /// A sign-in could not be renewed this time (a network failure, a timeout, a 5xx, an answer
    /// not understood): only this request is refused (C5). Holds the whole Copy text
    /// ([`EgressError::sign_in_refresh_failed`]).
    #[error("sign_in_refresh_failed: {0}")]
    SignInRefreshFailed(String),
    /// An MCP server's sign-in expired, or its renewal was refused for good (Phase 5 P16): the
    /// user signs in again. Holds the whole Copy text ([`EgressError::mcp_sign_in_needed`]).
    #[error("mcp_sign_in_needed: {0}")]
    McpSignInNeeded(String),
    /// An MCP server's sign-in could not be renewed this time (P16): only this request is
    /// refused. Holds the whole Copy text ([`EgressError::mcp_sign_in_refresh_failed`]).
    #[error("mcp_sign_in_refresh_failed: {0}")]
    McpSignInRefreshFailed(String),
}

impl EgressError {
    /// `sign_in_expired: <name> needs you to sign in again in Settings → Providers.` (Copy).
    pub fn sign_in_expired(name: &str) -> Self {
        Self::SignInExpired(format!(
            "{name} needs you to sign in again in Settings → Providers."
        ))
    }

    /// `sign_in_refresh_failed: Could not renew the <name> sign-in: <reason>. Try again.` (Copy).
    pub fn sign_in_refresh_failed(name: &str, reason: &str) -> Self {
        Self::SignInRefreshFailed(format!(
            "Could not renew the {name} sign-in: {reason}. Try again."
        ))
    }

    /// `mcp_sign_in_needed: <server> needs you to sign in again in Settings → MCP servers.`
    /// (Copy).
    pub fn mcp_sign_in_needed(server: &str) -> Self {
        Self::McpSignInNeeded(format!(
            "{server} needs you to sign in again in Settings → MCP servers."
        ))
    }

    /// `mcp_sign_in_refresh_failed: Could not renew the <server> sign-in: <reason>. Try again.`
    /// (Copy).
    pub fn mcp_sign_in_refresh_failed(server: &str, reason: &str) -> Self {
        Self::McpSignInRefreshFailed(format!(
            "Could not renew the {server} sign-in: {reason}. Try again."
        ))
    }
}

/// Where egress gets the access token of a sign-in whose method gives tokens
/// ([`crate::providers::OAuthResult::Tokens`]): it renews one that is about to expire first
/// (C5, plan Decision 3). Implemented by [`crate::signin::refresh::Refresher`].
pub trait TokenSource: Send + Sync {
    /// The access token to send for `binding` now, or why the request is refused
    /// ([`EgressError::SignInExpired`], [`EgressError::SignInRefreshFailed`]; for an MCP
    /// server's, [`EgressError::McpSignInNeeded`], [`EgressError::McpSignInRefreshFailed`]).
    fn access<'a>(
        &'a self,
        binding: &'a SecretBinding,
    ) -> futures::future::BoxFuture<'a, Result<zeroize::Zeroizing<String>, EgressError>>;
}

impl From<CapabilityError> for EgressError {
    fn from(e: CapabilityError) -> Self {
        match e {
            CapabilityError::Required(m) => Self::CapabilityRequired(m),
            CapabilityError::Denied(m) => Self::CapabilityDenied(m),
        }
    }
}

pub struct EgressConfig {
    /// Decides which origins `fetch` may reach (`/net` and `/model` requests).
    pub broker: Arc<Broker>,
    /// Secret bindings and their values, shared with whoever changes them (the agent
    /// refreshes it from its `SecretStore`).
    pub secrets: EgressSecrets,
    /// The model routes ([`routes`]), shared with whoever changes them: a hop matching one is
    /// reached through `model:<provider>`, and every hop to a route's origin is metered.
    /// Empty: every origin needs `net:`, and nothing is metered.
    pub model_routes: EgressRoutes,
    /// Test-only: real origin -> mock origin, applied at connect time after every policy
    /// check. Ignored (with an error log) unless built with the `test-hooks` feature.
    pub origin_rewrites: Vec<(String, String)>,
    /// Test-only: host -> address, answered by the SSRF resolver instead of a real lookup.
    /// Ignored (with an error log) unless built with the `test-hooks` feature.
    pub dns_overrides: Vec<(String, IpAddr)>,
    /// How long one hop may wait for its response headers, or for its connection to take more of its body.
    pub header_timeout: Duration,
    /// Where egress, placeholder refusals and SSRF blocks are recorded.
    pub audit: Arc<dyn AuditSink>,
    /// Counts and caps requests to provider origins. `None`: nothing is counted.
    pub budget: Option<Arc<ModelBudget>>,
    /// The configured MCP endpoints, and where observed `tools/list` answers are recorded.
    pub mcp: Arc<McpState>,
    /// Gives the access token of each sign-in whose method gives tokens, renewed when it is
    /// about to expire (C5). `None`: the value in [`Self::secrets`] is sent as it is.
    pub tokens: Option<Arc<dyn TokenSource>>,
    /// The Anytype link whose endpoint [`Self::mcp`] holds while `Ready` (see "Anytype" in the
    /// module docs). `None`: no Anytype rule applies.
    pub anytype: Option<Arc<AnytypeLink>>,
}

impl EgressConfig {
    /// A config with no secrets that asks `broker` and audits to `audit`, with a 60 s header
    /// timeout.
    pub fn new(audit: Arc<dyn AuditSink>, broker: Arc<Broker>) -> Self {
        Self {
            broker,
            secrets: EgressSecrets::default(),
            model_routes: EgressRoutes::default(),
            origin_rewrites: Vec::new(),
            dns_overrides: Vec::new(),
            header_timeout: Duration::from_secs(60),
            audit,
            budget: None,
            mcp: Arc::default(),
            tokens: None,
            anytype: None,
        }
    }
}

/// `scheme://host[:port]` of an `http`/`https` URL (default port dropped), else `None`.
pub(crate) fn origin_of(url: &Url) -> Option<String> {
    matches!(url.scheme(), "http" | "https").then(|| url.origin().ascii_serialization())
}

/// The secrets egress applies: bindings with their values. Cloning shares it; [`Self::replace`]
/// applies from the next hop of every egress holding a clone. `.1` is bumped on every
/// replacement ([`Self::subscribe`]).
///
/// Two layers: the sealed store's bindings ([`Self::replace`], [`Self::replace_with`]) and an
/// ephemeral layer held in memory only ([`Self::set_ephemeral`]: the Anytype key, never sealed).
/// A reload of the sealed layer keeps the ephemeral one, and the two never share a name.
#[derive(Clone)]
pub struct EgressSecrets(Arc<RwLock<Layers>>, Arc<watch::Sender<u64>>);

impl Default for EgressSecrets {
    fn default() -> Self {
        Self(Arc::default(), Arc::new(watch::Sender::new(0)))
    }
}

/// Both layers, and the set egress reads (`merged`, rebuilt on every change).
#[derive(Default)]
struct Layers {
    /// Zeroized when replaced or dropped (Phase 4b carry j).
    sealed: Vec<(SecretBinding, Zeroizing<String>)>,
    ephemeral: Vec<(SecretBinding, Zeroizing<String>)>,
    merged: Arc<SecretSet>,
}

impl Layers {
    /// Installs `sealed`, dropping (with a warning) any binding whose name the ephemeral layer
    /// holds, and rebuilds the merged set.
    fn set_sealed(&mut self, sealed: Vec<(SecretBinding, String)>) {
        self.sealed = sealed
            .into_iter()
            .map(|(b, v)| (b, Zeroizing::new(v)))
            .filter(|(b, _)| {
                let held = self.ephemeral.iter().any(|(e, _)| e.name == b.name);
                if held {
                    log::warn!(
                        "sealed secret {} dropped: an in-memory binding holds that name",
                        b.name
                    );
                }
                !held
            })
            .collect();
        self.merge();
    }

    fn merge(&mut self) {
        let bindings = self
            .sealed
            .iter()
            .map(|(b, v)| (b.clone(), v.as_str().to_owned()))
            .chain(
                self.ephemeral
                    .iter()
                    .map(|(b, v)| (b.clone(), v.as_str().to_owned())),
            )
            .collect();
        self.merged = Arc::new(SecretSet { bindings });
    }
}

#[derive(Default)]
struct SecretSet {
    bindings: Vec<(SecretBinding, String)>,
}

impl Drop for SecretSet {
    fn drop(&mut self) {
        for (_, v) in &mut self.bindings {
            v.zeroize();
        }
    }
}

impl EgressSecrets {
    pub fn new(bindings: Vec<(SecretBinding, String)>) -> Self {
        let s = Self::default();
        s.replace(bindings);
        s
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, Layers> {
        self.0.write().unwrap_or_else(|e| e.into_inner())
    }

    /// Replaces the sealed bindings; new hops use them. The ephemeral layer is kept.
    pub fn replace(&self, bindings: Vec<(SecretBinding, String)>) {
        self.write().set_sealed(bindings);
        self.1.send_modify(|n| *n += 1);
    }

    /// Replaces the sealed bindings with what `read` returns, holding the write lock while it
    /// runs, so concurrent refreshes cannot install an older read last. If `read` fails, egress
    /// is left with no sealed secrets at all (fail closed) and the error is returned. The
    /// ephemeral layer is kept either way.
    pub fn replace_with<E>(
        &self,
        read: impl FnOnce() -> Result<Vec<(SecretBinding, String)>, E>,
    ) -> Result<(), E> {
        let mut cur = self.write();
        let res = read();
        let (bindings, res) = match res {
            Ok(b) => (b, Ok(())),
            Err(e) => (Vec::new(), Err(e)),
        };
        cur.set_sealed(bindings);
        drop(cur);
        self.1.send_modify(|n| *n += 1);
        res
    }

    /// Installs `binding` with `value` in the ephemeral layer (memory only), replacing an
    /// ephemeral binding of the same name. Refused when a sealed binding has that name.
    pub fn set_ephemeral(
        &self,
        binding: SecretBinding,
        value: Zeroizing<String>,
    ) -> Result<(), String> {
        let mut cur = self.write();
        if cur.sealed.iter().any(|(b, _)| b.name == binding.name) {
            return Err(format!("a saved secret is named {}", binding.name));
        }
        cur.ephemeral.retain(|(b, _)| b.name != binding.name);
        cur.ephemeral.push((binding, value));
        cur.merge();
        drop(cur);
        self.1.send_modify(|n| *n += 1);
        Ok(())
    }

    /// Removes the ephemeral binding `name`, if any; the sealed layer is untouched.
    pub fn clear_ephemeral(&self, name: &str) {
        let mut cur = self.write();
        let before = cur.ephemeral.len();
        cur.ephemeral.retain(|(b, _)| b.name != name);
        if cur.ephemeral.len() == before {
            return;
        }
        cur.merge();
        drop(cur);
        self.1.send_modify(|n| *n += 1);
    }

    fn current(&self) -> Arc<SecretSet> {
        self.0
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .merged
            .clone()
    }

    /// Bumped whenever the bindings are replaced (the Inbox's key notes follow them).
    pub(crate) fn subscribe(&self) -> watch::Receiver<u64> {
        self.1.subscribe()
    }

    /// Whether secret `name` is bound with a non-empty value (an expired sign-in has none).
    /// Never the value.
    pub(crate) fn has_value(&self, name: &str) -> bool {
        self.current()
            .bindings
            .iter()
            .any(|(b, v)| b.name == name && !v.is_empty())
    }

    /// The bindings egress applies (both layers), without their values.
    pub fn bindings(&self) -> Vec<SecretBinding> {
        self.current()
            .bindings
            .iter()
            .map(|(b, _)| b.clone())
            .collect()
    }
}

/// The origin of a hop the origin rule allowed; only [`Inner::prepare_hop`] makes one, so
/// `send` is reached for authorized origins only.
struct HopOrigin {
    origin: String,
    /// A model route's origin, metered by the model budget.
    metered: bool,
    /// The private address a pinned hop connects to (see the module docs).
    pinned: Option<IpAddr>,
    /// The hop goes to an MCP endpoint.
    mcp: Option<McpUse>,
    /// The hop matches a model route marked "On my local network", so its connect skips the
    /// SSRF filter.
    local_route: bool,
    /// The hop goes to the live Anytype endpoint: it connects to exactly that address, and its
    /// loss signals reach the link (see "Anytype" in the module docs).
    anytype: Option<AnytypeHop>,
}

impl HopOrigin {
    /// A hop to `origin` with nothing else set.
    fn new(origin: String, metered: bool) -> Self {
        Self {
            origin,
            metered,
            pinned: None,
            mcp: None,
            local_route: false,
            anytype: None,
        }
    }
}

/// A hop to the live Anytype endpoint ([`anytype_reach`]).
#[derive(Debug, Clone)]
pub(crate) struct AnytypeHop {
    server: String,
    /// The one socket address the hop may connect to.
    addr: SocketAddr,
    /// [`AnytypeLink::ticket`] when the hop was readied: its loss signals name it.
    ticket: Option<(SocketAddr, u64)>,
}

/// A hop to an MCP endpoint, as [`mcp::classify`] read it.
struct McpUse {
    /// The endpoint is "On my local network": its connect skips the SSRF filter.
    local_network: bool,
    /// The endpoint's server: a 2xx answer's body is watched ([`BodyWatch`]).
    server: String,
    /// A `tools/list` or a handshake: its answer, pending from classification (C2). Dropped
    /// with the hop (an error, a redirect followed, a status that is not 2xx), it is recorded
    /// unreadable.
    list: Option<crate::mcp::Pending>,
    /// The server's generation when the hop was classified: a 401 is recorded under it.
    generation: u64,
    /// The SHA-256 of the token substituted for `mcp-<server>` on this hop, if any.
    token_hash: Option<[u8; 32]>,
}

/// The checked, immutable policy plus the client and open bodies.
struct Inner {
    broker: Arc<Broker>,
    secrets: EgressSecrets,
    /// [`EgressConfig::model_routes`], read afresh for every hop.
    routes: EgressRoutes,
    rewrites: HashMap<String, Url>,
    client: reqwest::Client,
    /// [`Self::client`] without the SSRF filter: only for an MCP endpoint or a model route
    /// marked "On my local network" (2e decision 11, 2g).
    lan_client: reqwest::Client,
    mcp: Arc<McpState>,
    /// The client's TLS configuration and resolver, for a client of a pinned hop.
    tls: rustls::ClientConfig,
    resolver: ssrf::SsrfResolver,
    header_timeout: Duration,
    audit: Arc<dyn AuditSink>,
    budget: Option<Arc<ModelBudget>>,
    /// [`EgressConfig::tokens`].
    tokens: Option<Arc<dyn TokenSource>>,
    /// [`EgressConfig::anytype`].
    anytype: Option<Arc<AnytypeLink>>,
    /// The client of each Anytype endpoint address ([`Inner::anytype_client`]).
    anytype_clients: Mutex<HashMap<SocketAddr, reqwest::Client>>,
    /// `fetch_open` calls waiting for response headers, by `requestId`; `fetch_abort` sets
    /// the flag to cancel one.
    pending: Mutex<HashMap<String, watch::Sender<bool>>>,
    /// Where `fetch_write` puts the bodies of those that are streamed.
    uploads: Mutex<HashMap<String, upload::Writer>>,
    /// The runtime's open bodies (`fetch_read`); a [`PrivateFetch`] has its own.
    bodies: Bodies,
}

/// Open response bodies by id, from 1.
struct Bodies {
    map: Mutex<HashMap<u64, Arc<OpenBody>>>,
    next_id: AtomicU64,
}

impl Bodies {
    fn new() -> Self {
        Self {
            map: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
        }
    }

    /// Adds `resp`'s body and returns its id. `observer` reads it as it is read (an MCP
    /// `tools/list` answer).
    fn insert(
        &self,
        resp: reqwest::Response,
        budget: Option<Arc<ModelBudget>>,
        observer: Option<BodyWatch>,
        upload: Option<Upload>,
    ) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (cancel, _) = watch::channel(false);
        self.map.lock().unwrap().insert(
            id,
            Arc::new(OpenBody {
                resp: tokio::sync::Mutex::new(Some(resp)),
                cancel,
                budget,
                observer: Mutex::new(observer),
                _upload: upload,
            }),
        );
        id
    }

    /// The next chunk of body `id`, or `None` at its end (the body is then closed).
    async fn read(&self, id: u64) -> Result<Option<bytes::Bytes>, EgressError> {
        let body = self
            .map
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .ok_or_else(|| EgressError::BadHandle(format!("no open fetch body {id}")))?;
        let mut cancelled = body.cancel.subscribe();
        let mut resp = body.resp.lock().await;
        let Some(r) = resp.as_mut() else {
            return Err(EgressError::Aborted(format!("fetch body {id} was aborted")));
        };
        enum Got {
            Chunk(Result<Option<bytes::Bytes>, reqwest::Error>),
            Cancelled,
        }
        let got = tokio::select! {
            c = r.chunk() => Got::Chunk(c),
            _ = cancelled.wait_for(|c| *c) => Got::Cancelled,
        };
        match got {
            Got::Chunk(Ok(Some(chunk))) => {
                if let Some(budget) = &body.budget {
                    budget.add_bytes(chunk.len() as u64);
                }
                if let Some(o) = body.observer.lock().unwrap().as_mut() {
                    o.push(&chunk);
                }
                Ok(Some(chunk))
            }
            Got::Chunk(Ok(None)) => {
                *resp = None;
                self.map.lock().unwrap().remove(&id);
                if let Some(o) = body.observer.lock().unwrap().take() {
                    o.finish();
                }
                Ok(None)
            }
            Got::Chunk(Err(e)) => {
                *resp = None;
                self.map.lock().unwrap().remove(&id);
                Err(network(e))
            }
            Got::Cancelled => {
                *resp = None;
                Err(EgressError::Aborted(format!("fetch body {id} was aborted")))
            }
        }
    }

    /// Closes every open body, cancelling reads in progress.
    fn abort_all(&self) {
        let ids: Vec<u64> = self.map.lock().unwrap().keys().copied().collect();
        for id in ids {
            self.abort(id);
        }
    }

    /// Closes body `id`, cancelling a read in progress; an unknown id is ignored.
    fn abort(&self, id: u64) {
        let body = self.map.lock().unwrap().remove(&id);
        if let Some(body) = body {
            body.cancel.send_replace(true);
            // Drop the connection now unless a read holds it; that read drops it on cancel.
            if let Ok(mut resp) = body.resp.try_lock() {
                *resp = None;
            }
        }
    }
}

/// Who a fetch is for: the tool call it names (its lease token; see "Leases") and the
/// extension its audit rows and refusals are attributed to.
#[derive(Clone, Copy, Default)]
struct Who<'a> {
    call: Option<&'a str>,
    ext: Option<&'a str>,
}

/// A response body JS reads with `fetch_read`.
struct OpenBody {
    resp: tokio::sync::Mutex<Option<reqwest::Response>>,
    /// Set to `true` by `fetch_abort`; cancels a read in progress.
    cancel: watch::Sender<bool>,
    /// Counts the bytes read, for a response from a provider origin.
    budget: Option<Arc<ModelBudget>>,
    /// Reads an MCP `tools/list` answer as JS reads it; taken at the end of the body.
    observer: Mutex<Option<BodyWatch>>,
    /// The request's streamed body, whose rest the server did not want: the connection stays until this is read.
    _upload: Option<Upload>,
}

pub struct Egress {
    inner: Arc<Inner>,
    io: tokio::runtime::Handle,
    /// Dropping it stops the I/O thread (and its runtime, connections and tasks).
    stop: oneshot::Sender<()>,
    /// The I/O thread, joined by [`Egress::shutdown`].
    thread: std::thread::JoinHandle<()>,
}

impl Egress {
    /// Builds the client (aws-lc-rs + webpki roots, no proxy, no automatic redirects) and starts
    /// the I/O thread.
    ///
    /// # Panics
    /// If the I/O thread or its runtime cannot be started, or the client cannot be built.
    pub fn new(cfg: EgressConfig) -> Self {
        // Ignore the error: a provider may already be installed (by an earlier Egress).
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();

        let tls = tls_config();

        let resolver = ssrf::SsrfResolver::new(cfg.dns_overrides);
        let client = client(&tls, &resolver, None).expect("egress HTTP client");
        let lan_client =
            self::client(&tls, &resolver.unfiltered(), None).expect("egress HTTP client");

        let rewrites = rewrites(cfg.origin_rewrites);

        let (stop, stopped) = oneshot::channel::<()>();
        let (handle_tx, handle_rx) = std::sync::mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("pidroid-egress".into())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("egress tokio runtime");
                let _ = handle_tx.send(rt.handle().clone());
                // Runs spawned I/O until the `Egress` is dropped; dropping `rt` then cancels
                // whatever is left, outside any async context.
                let _ = rt.block_on(stopped);
            })
            .expect("egress I/O thread");
        let io = handle_rx.recv().expect("egress I/O runtime handle");

        Self {
            inner: Arc::new(Inner {
                broker: cfg.broker,
                secrets: cfg.secrets,
                routes: cfg.model_routes,
                rewrites,
                client,
                lan_client,
                mcp: cfg.mcp,
                tls,
                resolver,
                header_timeout: cfg.header_timeout,
                audit: cfg.audit,
                budget: cfg.budget,
                tokens: cfg.tokens,
                anytype: cfg.anytype,
                anytype_clients: Mutex::new(HashMap::new()),
                pending: Mutex::new(HashMap::new()),
                uploads: Mutex::new(HashMap::new()),
                bodies: Bodies::new(),
            }),
            io,
            stop,
            thread,
        }
    }

    /// Stops the I/O thread and blocks until it has exited: in-flight requests are aborted and
    /// every connection is closed by then. (Dropping the `Egress` stops it too, without
    /// waiting.) Must not be called from an async context: it blocks.
    pub fn shutdown(self) {
        let Self { stop, thread, .. } = self;
        drop(stop);
        // A panicked I/O thread has exited too.
        let _ = thread.join();
    }

    /// Test-only: `host` now resolves to `ips` (a DNS answer that changed).
    #[cfg(feature = "test-hooks")]
    pub fn debug_set_dns(&self, host: &str, ips: Vec<IpAddr>) {
        self.inner.resolver.set_override(host, ips);
    }

    /// Test-only: `host`'s next lookups get `answers` in turn, then the last one (a name that
    /// rebinds between lookups).
    #[cfg(feature = "test-hooks")]
    pub fn debug_set_dns_answers(&self, host: &str, answers: Vec<Vec<IpAddr>>) {
        self.inner.resolver.set_answers(host, answers);
    }

    /// `fetch_open`, `fetch_write`, `fetch_read` and `fetch_abort`.
    pub fn host_fns(self: Arc<Self>) -> HashMap<String, HostFn> {
        let mut m: HashMap<String, HostFn> = HashMap::new();
        m.insert("fetch_open".into(), self.open_fn());
        m.insert("fetch_write".into(), self.host_fn(Inner::write));
        // These take no buffer.
        m.insert("fetch_read".into(), refuse_bufs(self.host_fn(Inner::read)));
        m.insert(
            "fetch_abort".into(),
            refuse_bufs(self.host_fn(Inner::abort)),
        );
        m
    }

    /// `fetch_open`. When the runtime ends, which drops the call, a body that it was still sending ends the request.
    fn open_fn(self: &Arc<Self>) -> HostFn {
        let egress = self.clone();
        let open = self.host_fn(Inner::open);
        Arc::new(move |msg: Message| {
            let id = serde_json::from_str(&msg.json)
                .ok()
                .and_then(|v| host_args::parse::<OpenArgs>(&v).ok())
                .filter(|a| is_stream(a.body.as_ref()))
                .and_then(|a| a.request_id);
            let answer = open(msg);
            let Some(id) = id else { return answer };
            let mut sender = Sender {
                egress: egress.clone(),
                id: Some(id),
            };
            async move {
                let answer = answer.await;
                sender.finished();
                answer
            }
            .boxed()
        })
    }

    /// A fetcher for Rust's own downloads (surface media, [`crate::media`]): every hop gets the
    /// same policy, SSRF and redirect checks as the runtime's `fetch`, but its open bodies are
    /// in a table of its own, so no runtime `fetch_read` or `fetch_abort` can name them. Its
    /// audit rows and refusals carry `ext: "media"`.
    pub fn private_fetch(self: &Arc<Self>) -> PrivateFetch {
        PrivateFetch {
            egress: self.clone(),
            bodies: Arc::new(Bodies::new()),
        }
    }

    /// Wraps `op`, run on the I/O thread. It takes the call's buffers and returns its reply's.
    fn host_fn<F, Fut>(self: &Arc<Self>, op: F) -> HostFn
    where
        F: Fn(Arc<Inner>, Value, Bufs) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(Value, Vec<Vec<u8>>), EgressError>> + Send + 'static,
    {
        let egress = self.clone();
        let op = Arc::new(op);
        Arc::new(move |msg: Message| {
            let inner = egress.inner.clone();
            let op = op.clone();
            let task = egress.io.spawn(async move {
                let args: Value = serde_json::from_str(&msg.json)
                    .map_err(|e| EgressError::Network(format!("bad host-call arguments: {e}")))?;
                op(inner, args, Bufs::new(msg.bufs)).await
            });
            // The result resolves a host promise, which starts a new CPU slice before JS
            // resumes (see `runtime::quickjs::host_function`).
            async move {
                let res = match task.await {
                    Ok(r) => r,
                    Err(e) => Err(EgressError::Network(format!("egress task failed: {e}"))),
                };
                res.map(|(v, bufs)| Message {
                    json: v.to_string(),
                    bufs,
                })
                .map_err(|e| e.to_string())
            }
            .boxed()
        })
    }
}

/// The runtime that sends the body of the request `id`. Dropped before that is over, it ends the request.
struct Sender {
    egress: Arc<Egress>,
    id: Option<String>,
}

impl Sender {
    fn finished(&mut self) {
        self.id = None;
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        let Some(id) = self.id.take() else { return };
        let inner = self.egress.inner.clone();
        // On the I/O thread, so after the `fetch_open` that names the body there.
        self.egress.io.spawn(async move {
            if let Some(w) = inner.uploads.lock().unwrap().get(&id) {
                w.abandon();
            }
        });
    }
}

/// Whether `fetch_open`'s `body` says that it comes from `fetch_write`.
fn is_stream(body: Option<&Value>) -> bool {
    body.is_some_and(|b| b.get("stream") == Some(&Value::Bool(true)))
}

/// Whether `b`'s placeholder fills one of its slots in a header of `req` not yet substituted,
/// on a hop to `origin`, one of `b`'s origins.
fn fills_slot(req: &PreparedRequest, b: &SecretBinding, origin: &str) -> bool {
    req.headers
        .iter()
        .any(|h| h.secret_origins.is_none() && b.slot_for(&h.name, &h.value).is_some())
        && b.origins
            .iter()
            .filter_map(|o| secrets::normalize_origin(o))
            .any(|o| o == origin)
}

/// The TLS client config every egress client shares: aws-lc-rs + webpki roots, `h2` and `http/1.1`.
pub(crate) fn tls_config() -> rustls::ClientConfig {
    let roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let mut tls = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .expect("aws-lc-rs supports the default TLS versions")
    .with_root_certificates(roots)
    .with_no_client_auth();
    tls.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    tls
}

/// The HTTP client (aws-lc-rs + webpki roots, no proxy, no automatic redirects) over `resolver`.
/// `pin`: `host` connects to that address only, never resolved (a local-network hop).
pub(crate) fn client(
    tls: &rustls::ClientConfig,
    resolver: &ssrf::SsrfResolver,
    pin: Option<(&str, IpAddr)>,
) -> reqwest::Result<reqwest::Client> {
    // `tls_backend_preconfigured` is what the deprecated `use_preconfigured_tls` calls.
    let mut b = reqwest::Client::builder()
        .tls_backend_preconfigured(tls.clone())
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .connect_timeout(Duration::from_secs(30))
        .dns_resolver(resolver.clone());
    if let Some((host, ip)) = pin {
        // The port comes from the URL.
        b = b.resolve(host, std::net::SocketAddr::new(ip, 0));
    }
    b.build()
}

/// Normalises test-only origin rewrites; ignores them outside `test-hooks` builds.
pub(crate) fn rewrites(list: Vec<(String, String)>) -> HashMap<String, Url> {
    if !cfg!(feature = "test-hooks") {
        if !list.is_empty() {
            log::error!(target: "pidroid::egress", "origin rewrites need the test-hooks feature; ignoring them");
        }
        return HashMap::new();
    }
    list.into_iter()
        .filter_map(|(from, to)| {
            // Ruling 8: a rewrite target must be loopback, or real keys could leave the device.
            if !is_loopback_origin(&to) {
                log::error!(target: "pidroid::egress", "ignoring non-loopback origin rewrite target {to:?}");
                return None;
            }
            let from = secrets::normalize_origin(&from)?;
            let to = Url::parse(&secrets::normalize_origin(&to)?).ok()?;
            Some((from, to))
        })
        .collect()
}

/// Whether `origin` is an `http`/`https` URL on `127.0.0.1`, `::1` or `localhost`.
pub(crate) fn is_loopback_origin(origin: &str) -> bool {
    use std::net::{Ipv4Addr, Ipv6Addr};
    let Ok(url) = Url::parse(origin) else {
        return false;
    };
    matches!(url.scheme(), "http" | "https")
        && match url.host() {
            Some(url::Host::Ipv4(ip)) => ip == Ipv4Addr::LOCALHOST,
            Some(url::Host::Ipv6(ip)) => ip == Ipv6Addr::LOCALHOST,
            Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
            None => false,
        }
}

/// `fetch_open`'s arguments; a mismatch is a `Network` error.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenArgs {
    /// Default `GET`.
    #[serde(default, deserialize_with = "lenient")]
    method: Option<String>,
    url: String,
    /// `[name, value]` pairs, checked one by one.
    #[serde(default, deserialize_with = "lenient")]
    headers: Vec<Value>,
    /// An attached buffer, or `{stream: true}`: `fetch_write` gives it. Absent or null: no body.
    #[serde(default)]
    body: Option<Value>,
    #[serde(default, deserialize_with = "lenient")]
    request_id: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    call: Option<String>,
    /// `"follow"` (default) or `"manual"`; anything else is `Network("bad redirect mode")`.
    #[serde(default, deserialize_with = "lenient")]
    redirect: Option<String>,
    /// Rust only ([`PrivateFetch::open_with`] without redirects; never from JS): with `manual`,
    /// a 3xx is returned as it is, its `Location` neither checked nor made absolute, since
    /// nothing will follow it or read it.
    #[serde(skip)]
    unchecked_3xx: bool,
}

/// `fetch_write`'s arguments. `data` is an attached buffer; absent or null: no bytes.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WriteArgs {
    request_id: String,
    done: bool,
    #[serde(default)]
    data: Option<Value>,
}

/// `{id}` of an open fetch body; a mismatch is `BadHandle`.
#[derive(Deserialize)]
struct IdArgs {
    id: u64,
}

/// `{requestId?}` of `fetch_abort`, which otherwise names a body by `id`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AbortArgs {
    #[serde(default, deserialize_with = "lenient")]
    request_id: Option<String>,
}

fn id_arg(args: &Value) -> Result<u64, EgressError> {
    host_args::parse::<IdArgs>(args)
        .map(|a| a.id)
        .map_err(|e| EgressError::BadHandle(format!("bad fetch id: {e}")))
}

/// Latin-1 view of header bytes, as `fetch` exposes byte strings.
fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| b as char).collect()
}

/// A reqwest error and its causes, without the URL (it may be a rewritten mock origin).
/// A resolver refusal anywhere in the chain is reported as `SsrfBlocked`.
fn network(e: reqwest::Error) -> EgressError {
    let mut cur: Option<&(dyn std::error::Error + 'static)> = Some(&e);
    while let Some(s) = cur {
        if let Some(b) = s.downcast_ref::<SsrfBlockedError>() {
            return EgressError::SsrfBlocked {
                host: b.host.clone(),
                ip: b.ip,
            };
        }
        cur = s.source();
    }
    let e = e.without_url();
    let mut msg = e.to_string();
    let mut cur = std::error::Error::source(&e);
    while let Some(s) = cur {
        msg.push_str(": ");
        msg.push_str(&s.to_string());
        cur = s.source();
    }
    EgressError::Network(msg)
}

/// The Anytype rule (see "Anytype" in the module docs) for a request to `url`, pinned to `pin`:
/// - it would reach the live endpoint's socket ([`crate::mcp::reaches_socket`]): `Some` when `endpoint_ok` and it
///   is unpinned to exactly the endpoint's URL, else refused [`ANYTYPE_OFF_ENDPOINT`];
/// - it would reach the link's last socket while the live endpoint is elsewhere or gone:
///   refused with the link's "not connected" text;
/// - else `None`: the ordinary rules apply.
///
/// Also the gate of a tool's declared `net:` requests ([`crate::agent`]'s `broker_check`), with
/// `endpoint_ok` false, so no card is ever filed for that socket.
pub(crate) fn anytype_reach(
    mcp: &McpState,
    link: &AnytypeLink,
    url: &Url,
    pin: Option<IpAddr>,
    endpoint_ok: bool,
) -> Result<Option<AnytypeHop>, EgressError> {
    let live = mcp.anytype_endpoint();
    let live_addr = live.as_ref().and_then(|e| match e.kind {
        EndpointKind::Anytype { addr } => Some(addr),
        EndpointKind::Http => None,
    });
    if let (Some(e), Some(addr)) = (&live, live_addr) {
        if crate::mcp::reaches_socket(url, pin, addr) {
            let exact =
                endpoint_ok && pin.is_none() && e.on && crate::mcp::without_fragment(url) == e.url;
            if !exact {
                return Err(EgressError::CapabilityDenied(ANYTYPE_OFF_ENDPOINT.into()));
            }
            return Ok(Some(AnytypeHop {
                server: e.server.clone(),
                addr,
                ticket: link.ticket().filter(|(a, _)| *a == addr),
            }));
        }
    }
    match link.last_addr() {
        Some(last) if Some(last) != live_addr && crate::mcp::reaches_socket(url, pin, last) => {
            Err(link.not_connected())
        }
        _ => Ok(None),
    }
}

/// Whether `req` is a `POST` of one JSON-RPC `initialize` request.
fn is_initialize(req: &PreparedRequest) -> bool {
    req.method.eq_ignore_ascii_case("POST")
        && req
            .body
            .as_deref()
            .and_then(mcp::request_id)
            .is_some_and(|(_, init)| init)
}

/// Whether `e` failed to connect, or its connection was refused, reset or aborted.
fn refused_or_reset(e: &reqwest::Error) -> bool {
    use std::io::ErrorKind;
    if e.is_connect() {
        return true;
    }
    let mut cur: Option<&(dyn std::error::Error + 'static)> = Some(e);
    while let Some(s) = cur {
        if let Some(io) = s.downcast_ref::<std::io::Error>() {
            if matches!(
                io.kind(),
                ErrorKind::ConnectionRefused
                    | ErrorKind::ConnectionReset
                    | ErrorKind::ConnectionAborted
                    | ErrorKind::BrokenPipe
            ) {
                return true;
            }
        }
        cur = s.source();
    }
    false
}

impl Inner {
    fn audit(&self, ext: Option<&str>, kind: AuditKind) {
        self.audit.record(AuditEvent {
            ext: ext.map(str::to_owned),
            kind,
        });
    }

    /// Audits a placeholder refusal for a request to `origin`; passes `e` through.
    fn audit_refusal(&self, ext: Option<&str>, origin: &str, e: EgressError) -> EgressError {
        if let EgressError::PlaceholderMisuse { place, .. } = &e {
            self.audit(
                ext,
                AuditKind::PlaceholderRefused {
                    origin: origin.to_string(),
                    place: place.clone(),
                },
            );
        }
        e
    }

    /// Audits a refusal of the hop's claim (who it names, or its route) as a refused tag
    /// header, at the tag's own name (pre-flight F4); passes `e` through. Called only where
    /// a claim is refused, so a refusal is known as one by where it is made, never by its text.
    fn refuse_claim(&self, ext: Option<&str>, origin: &str, e: EgressError) -> EgressError {
        self.audit(
            ext,
            AuditKind::PlaceholderRefused {
                origin: origin.to_string(),
                place: format!("header:{PROVIDER_TAG}"),
            },
        );
        e
    }

    /// Readies the hop to `req.url` (see the module docs): strips substituted secrets not
    /// bound to its origin, applies the placeholder rule with the current secrets, then the
    /// origin rule. `auths`
    /// holds the [`Authorized`] values of this `fetch_open`'s earlier hops; `who.call` is the
    /// tool call it names, whose leases count. `pin`: the hop's pin (see the module docs);
    /// `redirected`: the hop is a redirect's. A check that asks waits for the answer until
    /// `cancelled` turns `true`.
    ///
    /// The Anytype rule ([`Self::anytype_gate`]) comes first, before any secret is read.
    async fn prepare_hop(
        &self,
        req: &mut PreparedRequest,
        auths: &mut Vec<Authorized>,
        who: Who<'_>,
        pin: Option<HopPin>,
        redirected: bool,
        mut cancelled: Option<&mut watch::Receiver<bool>>,
    ) -> Result<HopOrigin, EgressError> {
        let Some(origin) = origin_of(&req.url) else {
            return Err(EgressError::OriginNotAllowed(format!(
                "unsupported scheme {}",
                req.url.scheme()
            )));
        };
        self.sign_in_gate(req, &origin, pin, who)?;
        let anytype = self.anytype_gate(req, &origin, pin, redirected, who)?;
        if let Some(a) = &anytype {
            // Nothing in PiDroid's path sends these; an extension's would only get a 403.
            req.headers.retain(|h| {
                !h.name.eq_ignore_ascii_case("origin") && !h.name.eq_ignore_ascii_case("referer")
            });
            if is_initialize(req) {
                self.anytype_port_check(a, &req.method, &origin, who, cancelled.as_deref_mut())
                    .await?;
            }
        }
        let here = crate::mcp::without_fragment(&req.url);
        // An MCP server's token (`mcp-<name>`) goes only to that server's exact endpoint URL
        // while it is on, never elsewhere on its origin (fix round 1, I1), and never on a
        // pinned hop. `token_of`: the one token this hop may carry.
        let token_of = pin
            .is_none()
            .then(|| self.mcp.endpoint_for(&req.url))
            .flatten()
            .map(|e| crate::mcp::secret_name(&e.server));
        // The model routes this hop is checked against, for its key and its reach. A provider's
        // key goes only on an unpinned hop matching one of that provider's routes.
        let routes = self.routes.current();
        // The hop's method and URL, owned so the rule does not borrow `req` (its body moves in
        // the placeholder dry run below).
        let (hop_method, hop_url) = (req.method.clone(), req.url.clone());
        let on_route = |provider: &str| {
            pin.is_none()
                && routes
                    .iter()
                    .any(|r| r.provider == provider && r.matches(&hop_method, &hop_url))
        };
        // A token or key substituted on an earlier hop goes only where it may go now (fix
        // round 2; 2g Task 2 fix round 1).
        req.headers.retain(|h| match &h.secret_origins {
            Some(origins) => {
                origins.contains(&origin)
                    && h.mcp_token.as_ref().is_none_or(|(url, name)| {
                        *url == here && token_of.as_deref() == Some(name.as_str())
                    })
                    && h.provider_key.as_deref().is_none_or(&on_route)
            }
            None => true,
        });
        let set = self.secrets.current();
        let mcp_secret = |name: &str| name.starts_with("mcp-");
        let excluded =
            |b: &SecretBinding| mcp_secret(&b.name) && token_of.as_deref() != Some(b.name.as_str());
        // The hop's own copy, when it needs one, is zeroized when dropped (Phase 4b carry i).
        let filtered: SecretSet;
        let bindings: &[(SecretBinding, String)] = if set.bindings.iter().any(|(b, _)| excluded(b))
        {
            filtered = SecretSet {
                bindings: set
                    .bindings
                    .iter()
                    .filter(|(b, _)| !excluded(b))
                    .cloned()
                    .collect(),
            };
            &filtered.bindings
        } else {
            &set.bindings
        };
        // The claim and the placeholder rules first, with no value (a dry run): a misused
        // placeholder or a refused claim is refused and audited as such, and never starts a
        // sign-in's refresh. The tag header leaves `req` here, before any header is indexed.
        // A misused placeholder is audited at its place, any other claim refusal at the tag's.
        let claim = secrets::hop_claim(req, bindings).map_err(|e| match e {
            EgressError::PlaceholderMisuse { .. } => self.audit_refusal(who.ext, &origin, e),
            e => self.refuse_claim(who.ext, &origin, e),
        })?;
        self.check_placeholders(req, bindings, &on_route)
            .map_err(|e| self.audit_refusal(who.ext, &origin, e))?;
        // An expired sign-in (an empty value, C5) is refused as such: its provider has no model
        // route any more, and an MCP server's sign-in needs the user (Phase 5 Task 10, audited).
        let expired = bindings
            .iter()
            .filter(|(b, v)| v.is_empty() && fills_slot(req, b, &origin))
            .find_map(|(b, _)| secrets::token_kind(b));
        match expired {
            Some(TokenKind::Provider(row, _)) => {
                return Err(EgressError::sign_in_expired(row.name));
            }
            Some(TokenKind::Mcp { server }) => {
                self.audit(
                    who.ext,
                    AuditKind::McpSignInRefresh {
                        server: server.clone(),
                        outcome: "refused: expired".into(),
                        issuer_host: String::new(),
                    },
                );
                return Err(EgressError::mcp_sign_in_needed(&server));
            }
            None => {}
        }
        secrets::check_provider_keys(req, bindings, on_route)
            .map_err(|e| self.audit_refusal(who.ext, &origin, e))?;
        // Whether a sign-in's token fills a slot of this hop: it is read, and renewed if it is
        // about to expire, only once every other check has passed (2h ruling 9, Phase 4b Task
        // 3), so a refused request never renews it.
        let renews = self.tokens.is_some()
            && bindings
                .iter()
                .any(|(b, _)| secrets::token_kind(b).is_some() && fills_slot(req, b, &origin));
        let mut hop = self
            .authorize_hop(
                req,
                origin,
                &routes,
                &claim,
                auths,
                who,
                pin,
                anytype.as_ref(),
                cancelled.as_deref_mut(),
            )
            .await?;
        hop.anytype = anytype;
        // A body to an endpoint goes as exactly `application/json`, so the server decodes the
        // very bytes egress parsed (fix round 3, I1; `classify_hop` allowed at most
        // `charset=utf-8`).
        if hop.mcp.is_some() && req.body.as_ref().is_some_and(|b| !b.is_empty()) {
            req.headers
                .retain(|h| !h.name.eq_ignore_ascii_case("content-type"));
            req.headers
                .push(PreparedHeader::new("content-type", "application/json"));
        }
        // The budget is checked here, without counting (the send counts it), so a request it
        // would refuse renews no token.
        if renews {
            self.check_budget(&hop)?;
        }
        let fresh = self
            .fresh_tokens(req, bindings, &hop.origin, cancelled)
            .await?;
        let bindings = fresh.as_ref().map_or(bindings, |f| &f.bindings);
        // The headers that will carry an MCP token: pinned to this URL from now on.
        let token_headers: Vec<(usize, String)> = req
            .headers
            .iter()
            .enumerate()
            .filter(|(_, h)| h.secret_origins.is_none())
            .filter_map(|(i, h)| {
                bindings
                    .iter()
                    .find(|(b, _)| mcp_secret(&b.name) && b.slot_for(&h.name, &h.value).is_some())
                    .map(|(b, _)| (i, b.name.clone()))
            })
            .collect();
        // The hash of the token this hop carries, for a 401's record (Phase 5 Task 9), taken
        // from the value in place (preflight F15: never copied).
        if let Some(m) = hop.mcp.as_mut() {
            m.token_hash = token_of
                .as_deref()
                .filter(|name| token_headers.iter().any(|(_, n)| n == name))
                .and_then(|name| bindings.iter().find(|(b, _)| b.name == name))
                .filter(|(_, v)| !v.is_empty())
                .map(|(_, v)| sha2::Sha256::digest(v.as_bytes()).into());
        }
        check_and_substitute(req, bindings)
            .map_err(|e| self.audit_refusal(who.ext, &hop.origin, e))?;
        for (i, name) in token_headers {
            if req.headers[i].secret_origins.is_some() {
                req.headers[i].mcp_token = Some((here.clone(), name));
            }
        }
        Ok(hop)
    }

    /// The route rule for provider keys and the placeholder rule of [`check_and_substitute`]
    /// for `req`, run on a copy of its headers with a stand-in for every value (no secret is
    /// read, and `req` is left as it is).
    fn check_placeholders(
        &self,
        req: &mut PreparedRequest,
        bindings: &[(SecretBinding, String)],
        on_route: &impl Fn(&str) -> bool,
    ) -> Result<(), EgressError> {
        let stand_in: Vec<(SecretBinding, String)> = bindings
            .iter()
            .map(|(b, _)| (b.clone(), "-".to_owned()))
            .collect();
        // The body is moved, not copied, into the dry run and back.
        let mut dry = PreparedRequest {
            method: req.method.clone(),
            url: req.url.clone(),
            headers: req.headers.clone(),
            body: req.body.take(),
            streamed: req.streamed,
            provider_tag: req.provider_tag.clone(),
        };
        // An expired sign-in (an empty value) lost its route with its provider: it is refused
        // `sign_in_expired` next, not as off its route.
        let routed: Vec<(SecretBinding, String)> = bindings
            .iter()
            .filter(|(_, v)| !v.is_empty())
            .map(|(b, _)| (b.clone(), "-".to_owned()))
            .collect();
        let checked = secrets::check_provider_keys(&dry, &routed, on_route)
            .and_then(|()| check_and_substitute(&mut dry, &stand_in));
        req.body = dry.body.take();
        checked
    }

    /// `bindings` with the current access token ([`TokenSource::access`]) of each sign-in whose
    /// method gives tokens (a provider's or an MCP server's, [`secrets::token_kind`]) and whose
    /// placeholder fills one of its slots in `req`, toward `origin`, one of its origins (plan
    /// Decision 3); `None` when there is none (or no token source). The wait ends `Aborted` when
    /// `cancelled` turns `true`; a refresh under way goes on without this request (C5).
    async fn fresh_tokens(
        &self,
        req: &PreparedRequest,
        bindings: &[(SecretBinding, String)],
        origin: &str,
        mut cancelled: Option<&mut watch::Receiver<bool>>,
    ) -> Result<Option<SecretSet>, EgressError> {
        let Some(tokens) = &self.tokens else {
            return Ok(None);
        };
        // A copy of the bindings, zeroized when dropped (Phase 4b carry i).
        let mut out: Option<SecretSet> = None;
        for (i, (b, _)) in bindings.iter().enumerate() {
            if secrets::token_kind(b).is_none() || !fills_slot(req, b, origin) {
                continue;
            }
            let access = tokens.access(b);
            let value = match cancelled.as_deref_mut() {
                Some(rx) => tokio::select! {
                    v = access => v?,
                    _ = rx.wait_for(|c| *c) => {
                        return Err(EgressError::Aborted("fetch was aborted".into()))
                    }
                },
                None => access.await?,
            };
            let slot = &mut out
                .get_or_insert_with(|| SecretSet {
                    bindings: bindings.to_vec(),
                })
                .bindings[i]
                .1;
            slot.zeroize();
            slot.push_str(&value);
        }
        Ok(out)
    }

    /// [`Broker::ask`] for `req` of `who`, the wait ended by `cancelled` turning `true`
    /// (`fetch_abort`): the fetch fails `Aborted` and its card is cancelled, as an aborted VFS,
    /// device or surface host call's is, except while the runtime closes, when the card stays
    /// pending for the call's rerun ([`Broker::ask_watching`]). A refusal of a fetch that names
    /// no call at all says how a request names its call; one whose call has ended does not.
    async fn ask(
        &self,
        req: &Request,
        who: Who<'_>,
        pin: Option<HopPin>,
        cancelled: Option<&mut watch::Receiver<bool>>,
    ) -> Result<Authorized, EgressError> {
        let aborted = || cancelled.as_ref().is_some_and(|rx| *rx.borrow());
        let watch = self.broker.abort_watch(cancelled.as_deref().cloned());
        match self
            .broker
            .ask_watching(req, who.ext, who.call, pin, watch, CardExtras::default())
            .await
        {
            Ok(auth) => Ok(auth),
            Err(_) if aborted() => Err(EgressError::Aborted("fetch was aborted".into())),
            // A request that names no call at all (an ended call's token names one that has
            // finished: no hint).
            Err(CapabilityError::Required(m)) if who.call.is_none() => Err(
                EgressError::CapabilityRequired(format!("{m}{NO_CALL_HINT}")),
            ),
            Err(e) => Err(e.into()),
        }
    }

    /// The origin rule for the hop to `origin`, against `routes` (the model routes current when
    /// the hop was readied) and the hop's `claim`: the hop's route is its claimed provider's
    /// ([`Self::claimed_route`]), checked before the MCP endpoint rule. A fresh [`Authorized`]
    /// is added to `auths`. A pinned local-network hop (`pin`) is authorized only by its own
    /// card's lease; a pinned same-origin hop by the `net:` rule, and either connects to its
    /// pinned address.
    #[allow(clippy::too_many_arguments)]
    async fn authorize_hop(
        &self,
        req: &PreparedRequest,
        origin: String,
        routes: &[ModelRoute],
        claim: &Claim,
        auths: &mut Vec<Authorized>,
        who: Who<'_>,
        pin: Option<HopPin>,
        anytype: Option<&AnytypeHop>,
        mut cancelled: Option<&mut watch::Receiver<bool>>,
    ) -> Result<HopOrigin, EgressError> {
        // A user job reaches its own pages and nothing else: no route, endpoint or grant adds
        // to them.
        if let Some(job) = self.broker.job_scope(who.call) {
            let net = Request::net(&req.method, req.url.as_str())
                .map_err(|e| EgressError::CapabilityDenied(format!("{origin}: {}", e.0)))?;
            auths.push(self.ask(&net, who, None, cancelled).await?);
            return Ok(HopOrigin {
                local_route: job.local(),
                ..HopOrigin::new(origin, false)
            });
        }
        // Every hop to a route's origin is metered, however it is authorized.
        let metered = routes.iter().any(|r| r.origin == origin && !r.tool);
        let route = self.claimed_route(req, &origin, routes, claim, pin, who.ext)?;
        // An MCP endpoint's URL: configuring the server is the grant; its body is checked
        // instead (decisions 3 and 11). Elsewhere on a configured server's origin (a pinned
        // hop included) the ordinary rules apply, and a `tools/call` in the body is asked too.
        let method = Method::from_bytes(req.method.as_bytes())
            .map_err(|_| EgressError::Network(format!("invalid method {:?}", req.method)))?;
        let hop = mcp::classify_hop(
            &self.mcp,
            &method,
            &req.url,
            req.body.as_deref(),
            pin.is_some(),
            &req.headers
                .iter()
                .map(|h| (h.name.as_str(), h.value.as_str()))
                .collect::<Vec<_>>(),
        );
        // What is checked there is the body.
        if req.streamed && !matches!(hop, Ok(McpHop::NotMcp)) {
            return Err(EgressError::McpRefused(STREAMED.into()));
        }
        let hop = hop?;
        // Every request Rust lets through to an endpoint: a response with its id is not a stray.
        let sent = |e: &Endpoint| {
            if let Some((id, init)) = req.body.as_deref().and_then(mcp::request_id) {
                self.mcp.sent_request(&e.server, &id, init);
            }
        };
        let use_of = |e: &Endpoint, list, generation| {
            Some(McpUse {
                local_network: e.local_network,
                server: e.server.clone(),
                list,
                generation,
                token_hash: None,
            })
        };
        // The Anytype endpoint is reached as its endpoint or not at all: if it went since the
        // gate (a loss), the hop never falls through to the ordinary rules (and a `net:` card).
        if let Some(a) = anytype {
            let at_endpoint = match &hop {
                McpHop::Plain(e, _) | McpHop::Call(e, _, _) => Some(e),
                McpHop::Observed { endpoint, .. } => Some(endpoint),
                McpHop::NotMcp | McpHop::OnOrigin(_) => None,
            };
            let same = at_endpoint.is_some_and(|e| {
                e.server == a.server && e.kind == (EndpointKind::Anytype { addr: a.addr })
            });
            if !same {
                let e = self.anytype_link_refusal();
                return Err(self.refuse_socket(who, &req.method, &origin, e));
            }
        }
        let also = match hop {
            McpHop::NotMcp => None,
            McpHop::OnOrigin(call) => call,
            McpHop::Plain(e, generation) => {
                sent(&e);
                return Ok(HopOrigin {
                    mcp: use_of(&e, None, generation),
                    ..HopOrigin::new(origin, metered)
                });
            }
            McpHop::Call(e, call, generation) => {
                self.ask(&call, who, None, cancelled.as_deref_mut()).await?;
                sent(&e);
                return Ok(HopOrigin {
                    mcp: use_of(&e, None, generation),
                    ..HopOrigin::new(origin, metered)
                });
            }
            McpHop::Observed {
                endpoint,
                id,
                what,
                generation,
            } => {
                sent(&endpoint);
                let list = Some(crate::mcp::Pending::begin(
                    &self.mcp,
                    &endpoint.server,
                    &id,
                    what,
                    generation,
                ));
                return Ok(HopOrigin {
                    mcp: use_of(&endpoint, list, generation),
                    ..HopOrigin::new(origin, metered)
                });
            }
        };
        let cancel = cancelled.as_deref_mut();
        let hop = self
            .authorize_origin(req, origin, metered, route, auths, who, pin, cancel)
            .await?;
        if let Some((_, call)) = also {
            self.ask(&call, who, None, cancelled).await?;
        }
        Ok(hop)
    }

    /// The model route of the hop to `origin` (spec "The request names its provider", Q16):
    /// the route of the provider `P` its `claim` names (its key's provider, else its tag's),
    /// chosen by [`routes::choose_route`], never by the hop's address alone.
    /// - `P` named by its tag alone while `P` has a saved key or sign-in
    ///   ([`Claim::tag_only_bound`]), on one of its routes: refused `provider <P> is named
    ///   without its saved key` (Phase 4 Task 9, preflight F3(c)).
    /// - `P`'s key on one of its routes beside another credential ([`Claim::stray_credential`]):
    ///   refused `a request to provider <P> carries a credential other than its saved key
    ///   (<place>)` (fix round 1).
    /// - `P` named and on one of its routes: that route.
    /// - `P` named and on none: refused `provider <P> is not configured` when `P` has no route
    ///   in `routes`, else `provider <P> has no route for this request`.
    /// - `P` named on a pinned hop (on no route): refused `provider <P> has no route for this
    ///   request`.
    /// - No provider named, on an unpinned hop that some route matches: refused `a model
    ///   request names no provider`.
    /// - No provider named otherwise: `None`, and the hop goes by `net:`.
    ///
    /// Each refusal is `CapabilityDenied`, audited as a refused tag header.
    fn claimed_route<'r>(
        &self,
        req: &PreparedRequest,
        origin: &str,
        routes: &'r [ModelRoute],
        claim: &Claim,
        pin: Option<HopPin>,
        ext: Option<&str>,
    ) -> Result<Option<&'r ModelRoute>, EgressError> {
        let refuse = |why: String| {
            let e = EgressError::CapabilityDenied(format!("{origin}: {why}"));
            self.refuse_claim(ext, origin, e)
        };
        let named = claim.key.as_deref().or(claim.tag.as_deref());
        let Some(provider) = named else {
            let on_route = pin.is_none()
                && routes
                    .iter()
                    .any(|r| !r.tool && r.matches(&req.method, &req.url));
            return match on_route {
                true => Err(refuse("a model request names no provider".into())),
                false => Ok(None),
            };
        };
        let no_route = || refuse(format!("provider {provider} has no route for this request"));
        if pin.is_some() {
            return Err(no_route());
        }
        match routes::choose_route(routes, &req.method, &req.url, provider) {
            // Only a bound provider's own credential names it on its route (F3(c)).
            Some(_) if claim.tag_only_bound => Err(refuse(format!(
                "provider {provider} is named without its saved key"
            ))),
            // Nor does it ride beside another credential (fix round 1).
            Some(_) if claim.stray_credential.is_some() => Err(refuse(format!(
                "a request to provider {provider} carries a credential other than its saved key ({})",
                claim.stray_credential.as_deref().unwrap_or_default()
            ))),
            // A tool origin: the hop names the provider and carries its key, and goes by `net:`.
            Some(route) if route.tool => Ok(None),
            Some(route) => Ok(Some(route)),
            None if routes.iter().any(|r| r.provider == provider) => Err(no_route()),
            None => Err(refuse(format!("provider {provider} is not configured"))),
        }
    }

    /// The `net:`/`model:` part of [`Self::authorize_hop`]: everything but the MCP endpoint
    /// rule. `metered`: `origin` is a route's; `route`: the hop's claimed route
    /// ([`Self::claimed_route`]), `None` on a pinned hop or a hop that names no provider and is on
    /// no route (it goes by `net:`).
    #[allow(clippy::too_many_arguments)]
    async fn authorize_origin(
        &self,
        req: &PreparedRequest,
        origin: String,
        metered: bool,
        route: Option<&ModelRoute>,
        auths: &mut Vec<Authorized>,
        who: Who<'_>,
        pin: Option<HopPin>,
        mut cancelled: Option<&mut watch::Receiver<bool>>,
    ) -> Result<HopOrigin, EgressError> {
        // A request that cannot be stated as a request is refused, never let through.
        let invalid = |e: crate::broker::RequestError| {
            EgressError::CapabilityDenied(format!("{origin}: {}", e.0))
        };
        if let (Some(p @ HopPin { ip, local: true }), Some(_)) = (pin, who.call) {
            let net = Request::net(&req.method, req.url.as_str()).map_err(invalid)?;
            let auth = self
                .ask(&net, who, Some(p), cancelled.as_deref_mut())
                .await?;
            auths.push(auth);
            return Ok(HopOrigin {
                pinned: Some(ip),
                ..HopOrigin::new(origin, metered)
            });
        }
        // An unpinned hop on its claimed provider's route: `call /model/<provider>`, never `/net`.
        if let Some(route) = route {
            let model = Request::model(&route.provider).map_err(invalid)?;
            self.ask(&model, who, None, cancelled.as_deref_mut())
                .await?;
            return Ok(HopOrigin {
                local_route: route.local_network,
                ..HopOrigin::new(origin, metered)
            });
        }
        let net = Request::net(&req.method, req.url.as_str()).map_err(invalid)?;
        if !auths
            .iter()
            .any(|a| self.broker.covered_by(a, &net, pin.is_some(), who.call))
        {
            auths.push(self.ask(&net, who, pin, cancelled).await?);
        }
        Ok(HopOrigin {
            pinned: pin.map(|p| p.ip),
            ..HopOrigin::new(origin, metered)
        })
    }

    /// The Anytype rule for the hop to `req.url` (see "Anytype" in the module docs): `Some` for
    /// an unpinned first hop to exactly the live endpoint's URL; a refusal for any other hop
    /// that would reach the live endpoint's socket, or the link's last one while the live
    /// endpoint is elsewhere or gone; `None` otherwise.
    fn anytype_gate(
        &self,
        req: &PreparedRequest,
        origin: &str,
        pin: Option<HopPin>,
        redirected: bool,
        who: Who<'_>,
    ) -> Result<Option<AnytypeHop>, EgressError> {
        let Some(link) = &self.anytype else {
            return Ok(None);
        };
        let pin = pin.map(|p| p.ip);
        anytype_reach(&self.mcp, link, &req.url, pin, !redirected)
            .map_err(|e| self.refuse_socket(who, &req.method, origin, e))
    }

    /// Refuses a hop that would reach the loopback listener of a sign-in in progress (any
    /// spelling of its socket, pinned or not, whatever `net:` allows; [`SIGN_IN_UNREACHABLE`]),
    /// audited as a refused `net:` use, with no card.
    fn sign_in_gate(
        &self,
        req: &PreparedRequest,
        origin: &str,
        pin: Option<HopPin>,
        who: Who<'_>,
    ) -> Result<(), EgressError> {
        let pin = pin.map(|p| p.ip);
        let listener = |port| SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
        if crate::signin::listener::open_ports()
            .into_iter()
            .any(|port| crate::mcp::reaches_socket(&req.url, pin, listener(port)))
        {
            return Err(self.refuse_socket(
                who,
                &req.method,
                origin,
                EgressError::CapabilityDenied(SIGN_IN_UNREACHABLE.into()),
            ));
        }
        Ok(())
    }

    /// What a hop that reached Anytype while it is not usable is refused with: the link's
    /// "not connected" text.
    fn anytype_link_refusal(&self) -> EgressError {
        match &self.anytype {
            Some(link) => link.not_connected(),
            None => EgressError::CapabilityDenied(ANYTYPE_OFF_ENDPOINT.into()),
        }
    }

    /// Audits the refusal of a `method` hop to `origin` that would reach a reserved local
    /// socket (Anytype's, a sign-in listener's) as a refused `net` use (no card, no notice): the
    /// hop's own verb, and the conversation and thread of the tool call `who` names, if live
    /// (final review M6). Passes `e` through.
    fn refuse_socket(
        &self,
        who: Who<'_>,
        method: &str,
        origin: &str,
        e: EgressError,
    ) -> EgressError {
        let at = self.broker.call_attribution(who.call);
        self.audit(
            who.ext,
            AuditKind::CapabilityDenied {
                verb: crate::broker::path::Verb::for_method(&method.to_ascii_uppercase())
                    .as_str()
                    .into(),
                path: url::Url::parse(origin)
                    .ok()
                    .and_then(|u| crate::broker::path::net_origin(&u).ok())
                    .map_or_else(|| origin.to_owned(), |p| p.to_string()),
                conversation: at.conversation,
                thread: at.thread,
            },
        );
        e
    }

    /// The port check before an `initialize` to the Anytype endpoint `a`
    /// ([`AnytypeLink::check_port`]); a refusal is audited, and `cancelled` ends the wait.
    async fn anytype_port_check(
        &self,
        a: &AnytypeHop,
        method: &str,
        origin: &str,
        who: Who<'_>,
        cancelled: Option<&mut watch::Receiver<bool>>,
    ) -> Result<(), EgressError> {
        let Some(link) = &self.anytype else {
            return Ok(());
        };
        let check = link.check_port(&a.server);
        let res = match cancelled {
            Some(rx) => tokio::select! {
                r = check => r,
                _ = rx.wait_for(|c| *c) => {
                    return Err(EgressError::Aborted("fetch was aborted".into()))
                }
            },
            None => check.await,
        };
        res.map_err(|e| self.refuse_socket(who, method, origin, e))
    }

    /// The client of the Anytype endpoint at `addr`: built for exactly that socket address (no
    /// proxy, no SSRF resolver, no redirects), cached per address.
    fn anytype_client(&self, addr: SocketAddr) -> Result<reqwest::Client, EgressError> {
        let mut clients = self.anytype_clients.lock().unwrap();
        if let Some(c) = clients.get(&addr) {
            return Ok(c.clone());
        }
        let c = reqwest::Client::builder()
            .tls_backend_preconfigured(self.tls.clone())
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .connect_timeout(Duration::from_secs(30))
            .build()
            .map_err(network)?;
        if clients.len() >= MAX_ANYTYPE_CLIENTS {
            clients.clear();
        }
        clients.insert(addr, c.clone());
        Ok(c)
    }

    /// A hop to the Anytype endpoint failed as `why`: the link is told, for the ticket the hop
    /// was readied under. Returns what the hop is refused with: the link's "Anytype is not
    /// connected" Copy in its new state (`DESIGN` Copy, "Agent, not connected"), never the
    /// transport text or the 401 body. `None` only with no link.
    fn anytype_failed(&self, origin: &HopOrigin, why: HopFailure) -> Option<EgressError> {
        let link = self.anytype.as_ref()?;
        Some(
            match origin.anytype.as_ref().and_then(|a| Some((a, a.ticket?))) {
                Some((a, ticket)) => link.hop_failed(&a.server, ticket, why),
                None => link.not_connected(),
            },
        )
    }

    /// The SSRF check for an IP-literal connect host (reqwest never resolves those). A blocked
    /// address passes only as the authorized hop origin's own literal, or as the loopback
    /// target of a test-only rewrite of that origin.
    fn check_literal(&self, connect: &Url, origin: &HopOrigin) -> Result<(), EgressError> {
        let ip: IpAddr = match connect.host() {
            Some(url::Host::Ipv4(a)) => a.into(),
            Some(url::Host::Ipv6(a)) => a.into(),
            _ => return Ok(()),
        };
        let authorized = || match self.rewrites.get(&origin.origin) {
            Some(to) => origin_of(to) == origin_of(connect) && ip.is_loopback(),
            None => origin_of(connect).as_deref() == Some(origin.origin.as_str()),
        };
        if !is_blocked(ip) || authorized() {
            return Ok(());
        }
        Err(EgressError::SsrfBlocked {
            host: connect.host_str().unwrap_or_default().to_string(),
            ip,
        })
    }

    /// The URL actually connected to: `url` with a test-only origin rewrite applied.
    fn connect_url(&self, url: &Url, origin: &HopOrigin) -> Url {
        let Some(to) = self.rewrites.get(&origin.origin) else {
            return url.clone();
        };
        let mut out = to.clone();
        out.set_path(url.path());
        out.set_query(url.query());
        out
    }

    /// `fetch_open`: the response's head, its body added to the runtime's table.
    async fn open(
        self: Arc<Self>,
        args: Value,
        bufs: Bufs,
    ) -> Result<(Value, Vec<Vec<u8>>), EgressError> {
        let a: OpenArgs = host_args::parse(&args)
            .map_err(|e| EgressError::Network(format!("bad host-call arguments: {e}")))?;
        let call = a.call.clone();
        let who = Who {
            call: call.as_deref(),
            ext: None,
        };
        let (mut head, resp, budget, observer, upload) = self.fetch(a, bufs, who).await?;
        head["id"] = json!(self.bodies.insert(resp, budget, observer, upload));
        Ok((head, Vec::new()))
    }

    /// Sends the request `a` describes and follows its redirects (see the module docs).
    /// Returns the final response's head (without an `id`), the response, the model budget
    /// its body counts against (for a provider's origin), the observer of its body (a
    /// successful answer to an MCP `tools/list`), and what is left of the request's streamed body.
    async fn fetch(
        self: &Arc<Self>,
        a: OpenArgs,
        mut bufs: Bufs,
        who: Who<'_>,
    ) -> Result<
        (
            Value,
            reqwest::Response,
            Option<Arc<ModelBudget>>,
            Option<BodyWatch>,
            Option<Upload>,
        ),
        EgressError,
    > {
        let manual = match a.redirect.as_deref() {
            None | Some("follow") => false,
            Some("manual") => true,
            Some(_) => return Err(EgressError::Network("bad redirect mode".into())),
        };
        let unchecked_3xx = a.unchecked_3xx;
        let url =
            Url::parse(&a.url).map_err(|e| EgressError::Network(format!("invalid URL: {e}")))?;
        let mut headers = Vec::new();
        for pair in &a.headers {
            match pair.as_array().map(Vec::as_slice) {
                Some([Value::String(n), Value::String(v)]) => {
                    headers.push(PreparedHeader::new(n.clone(), v.clone()))
                }
                _ => return Err(EgressError::Network("bad header pair".into())),
            }
        }
        let streamed = is_stream(a.body.as_ref());
        let body = match &a.body {
            None => None,
            Some(_) if streamed => None,
            Some(v) => Some(
                bufs.take(v)
                    .ok_or_else(|| EgressError::Network("bad request body".into()))?,
            ),
        };
        let mut req = PreparedRequest {
            method: a.method.unwrap_or_else(|| "GET".into()),
            url,
            headers,
            body,
            streamed,
            provider_tag: None,
        };
        // Registered before the first await, so a `fetch_abort` sent after this call finds it.
        let cancel = match a.request_id.as_deref() {
            Some(rid) => Some(PendingGuard::register(self, rid)?),
            None => None,
        };
        let mut upload = match &cancel {
            Some(guard) if streamed => Some(guard.upload()),
            None if streamed => {
                return Err(EgressError::Network(
                    "a streamed request body needs a requestId".into(),
                ))
            }
            _ => None,
        };
        let mut cancelled = cancel.as_ref().map(|g| g.rx.clone());

        // This fetch's authorizations; never leave this call (ruling B3).
        let mut auths = Vec::new();
        let mut origin = self
            .prepare_hop(&mut req, &mut auths, who, None, false, cancelled.as_mut())
            .await?;
        req.headers.retain(|h| {
            !FORBIDDEN_REQUEST_HEADERS
                .iter()
                .any(|f| h.name.eq_ignore_ascii_case(f))
        });

        let mut redirects = 0;
        // `manual`: the checked, absolute `Location` of the 3xx returned.
        let mut hop = None;
        // The server of the first endpoint this fetch went through (fix round 2): a redirect
        // from it is followed (Starlette-mounted servers 307 `/mcp` to `/mcp/`), and the final
        // body is watched wherever it lands, so an answer there is never unseen.
        let mut through: Option<String> = None;
        let resp = loop {
            self.admit(&req, &origin)?;
            if let Some(m) = &origin.mcp {
                through.get_or_insert_with(|| m.server.clone());
            }
            let resp = self
                .send(&req, &origin, who.ext, upload.as_ref(), cancelled.as_mut())
                .await?;
            let status = resp.status();
            if redirects == 0 {
                self.record_challenge(&origin, &resp);
            }
            let location = resp.headers().get(LOCATION).cloned();
            let Some(location) = location.filter(|_| status.is_redirection()) else {
                break resp;
            };
            if !matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308) {
                break resp;
            }
            // Anytype never redirects: nothing goes to `Location`, nor is it handed to JS.
            if origin.anytype.is_some() {
                return Err(EgressError::McpRefused(ANYTYPE_REDIRECT.into()));
            }
            if manual {
                if !unchecked_3xx {
                    hop = Some(self.manual_location(&req.url, &location, &origin, who)?);
                }
                break resp;
            }
            drop(resp);
            // The Fetch standard's: a body from a stream cannot be sent again, and only a 303 asks for none.
            if req.streamed && status != StatusCode::SEE_OTHER {
                return Err(EgressError::Network(format!(
                    "the server answered with a redirect ({}), and a request body from a stream is sent only once",
                    status.as_u16()
                )));
            }
            upload = None;
            if redirects == MAX_REDIRECTS {
                return Err(EgressError::Network(format!(
                    "more than {MAX_REDIRECTS} redirects"
                )));
            }
            redirects += 1;
            secrets::check_location(location.as_bytes())
                .map_err(|e| self.audit_refusal(who.ext, &origin.origin, e))?;
            let location = location
                .to_str()
                .map_err(|_| EgressError::Network("redirect location is not ASCII".into()))?;
            let next = req
                .url
                .join(location)
                .map_err(|e| EgressError::Network(format!("bad redirect location: {e}")))?;
            // Fix round 3: a redirect from one server's endpoint onto another configured
            // server's endpoint is refused before it is classified (B's ids and token stay B's),
            // and the first server is tainted: its client reads whatever came back.
            if let Some(a) = &through {
                let other = self
                    .mcp
                    .endpoint_and_generation(&next)
                    .filter(|(e, _)| e.server != *a);
                if let Some((b, _)) = other {
                    self.mcp.taint(a);
                    return Err(EgressError::McpRefused(format!(
                        "MCP server {a} redirected a request to server {}'s endpoint",
                        b.server
                    )));
                }
            }
            origin = self
                .redirect_hop(
                    &mut req,
                    status,
                    next,
                    &origin,
                    &mut auths,
                    who,
                    cancelled.as_mut(),
                )
                .await?;
        };

        drop(cancel);
        let status = resp.status();
        let headers: Vec<Value> = resp
            .headers()
            .iter()
            .map(|(k, v)| match &hop {
                Some(hop) if k == LOCATION => json!([k.as_str(), hop.as_str()]),
                _ => json!([k.as_str(), latin1(v.as_bytes())]),
            })
            .collect();
        let head = json!({
            "status": status.as_u16(),
            "statusText": status.canonical_reason().unwrap_or(""),
            "url": req.url.as_str(),
            "headers": headers,
        });
        // Every 2xx answer from an endpoint is watched (C2), and so is the final answer of a
        // fetch redirected from one (fix round 2); an observed request's answer that is not 2xx,
        // or whose hop was redirected, was recorded unreadable when its hop went.
        let watched = match origin.mcp.take() {
            Some(m) => Some((m.server, m.list)),
            None => through.map(|server| (server, None)),
        };
        let observer = match watched {
            Some((server, list)) if status.is_success() => {
                // All values, joined as `Headers.get` joins them for pi-mcp.
                let content_type = resp
                    .headers()
                    .get_all(reqwest::header::CONTENT_TYPE)
                    .iter()
                    .map(|v| latin1(v.as_bytes()))
                    .collect::<Vec<_>>()
                    .join(", ");
                Some(BodyWatch::new(
                    self.mcp.clone(),
                    server,
                    list,
                    status.as_u16(),
                    &content_type,
                ))
            }
            _ => None,
        };
        Ok((
            head,
            resp,
            self.budget.clone().filter(|_| origin.metered),
            observer,
            // Nothing is left of one that was sent, nor is its connection waiting for more.
            upload.filter(|u| !u.is_sent()),
        ))
    }

    /// A 401 (or 403 `insufficient_scope`) on the first hop of a fetch, when it is a
    /// configured server's exact endpoint, unpinned and not Anytype's, is recorded from its own
    /// head ([`mcp::record_challenge`]). A hop a redirect led to never is.
    fn record_challenge(&self, origin: &HopOrigin, resp: &reqwest::Response) {
        let Some(m) = &origin.mcp else { return };
        if origin.pinned.is_some() || origin.anytype.is_some() {
            return;
        }
        let status = resp.status().as_u16();
        if !matches!(status, 401 | 403) {
            return;
        }
        let values: Vec<String> = resp
            .headers()
            .get_all(reqwest::header::WWW_AUTHENTICATE)
            .iter()
            .map(|v| latin1(v.as_bytes()))
            .collect();
        let joined = (!values.is_empty()).then(|| values.join(", "));
        let at_ms = i64::try_from(self.broker.clock().now_ms()).unwrap_or(i64::MAX);
        mcp::record_challenge(
            &self.mcp,
            &m.server,
            m.generation,
            status,
            joined.as_deref(),
            m.token_hash,
            at_ms,
        );
    }

    /// `manual` mode: the 3xx `Location` `raw` of the hop to `base` (origin `origin`), checked
    /// as a hop target and made absolute: the placeholder rule (audited), ASCII, and http(s)
    /// (else `OriginNotAllowed`). Nothing is resolved, pinned or connected to: a fetch of it is
    /// a new request.
    fn manual_location(
        &self,
        base: &Url,
        raw: &HeaderValue,
        origin: &HopOrigin,
        who: Who<'_>,
    ) -> Result<Url, EgressError> {
        secrets::check_location(raw.as_bytes())
            .map_err(|e| self.audit_refusal(who.ext, &origin.origin, e))?;
        let location = raw
            .to_str()
            .map_err(|_| EgressError::Network("redirect location is not ASCII".into()))?;
        let next = base
            .join(location)
            .map_err(|e| EgressError::Network(format!("bad redirect location: {e}")))?;
        if origin_of(&next).is_none() {
            return Err(EgressError::OriginNotAllowed(format!(
                "unsupported scheme {}",
                next.scheme()
            )));
        }
        Ok(next)
    }

    /// The address a hop to `url` would connect to when every address its host resolves to
    /// is blocked (the first of them), else `None` (a public address, or a failed lookup,
    /// which the SSRF filter handles at connect).
    async fn local_address(&self, url: &Url) -> Option<IpAddr> {
        let addrs = match url.host()? {
            url::Host::Ipv4(a) => vec![a.into()],
            url::Host::Ipv6(a) => vec![a.into()],
            url::Host::Domain(d) => {
                let lookup = self.resolver.lookup(d);
                tokio::time::timeout(self.header_timeout, lookup)
                    .await
                    .ok()?
                    .ok()?
            }
        };
        let first = *addrs.first()?;
        addrs.iter().all(|ip| is_blocked(*ip)).then_some(first)
    }

    /// Moves `req` (the hop to `prev`) to the redirect target `next`: rewrites the method and
    /// body as `fetch` does, pins the new hop for a live call ([`Self::follow_pin`]), then readies
    /// it ([`Self::prepare_hop`]). Returns the new origin.
    #[allow(clippy::too_many_arguments)]
    async fn redirect_hop(
        &self,
        req: &mut PreparedRequest,
        status: StatusCode,
        next: Url,
        prev: &HopOrigin,
        auths: &mut Vec<Authorized>,
        who: Who<'_>,
        cancelled: Option<&mut watch::Receiver<bool>>,
    ) -> Result<HopOrigin, EgressError> {
        let to_get = match status.as_u16() {
            303 => req.method != "HEAD",
            301 | 302 => req.method == "POST",
            _ => false,
        };
        if to_get {
            req.method = "GET".into();
            req.body = None;
            req.streamed = false;
            req.headers
                .retain(|h| !BODY_HEADERS.iter().any(|b| h.name.eq_ignore_ascii_case(b)));
        }
        req.url = next;
        let pin = self.follow_pin(req, prev, who).await?;
        self.prepare_hop(req, auths, who, pin, true, cancelled)
            .await
    }

    /// The pin of `follow` mode's redirect hop `req` from the hop to `prev`, for a fetch that
    /// names a live call (see the module docs): the one stored on the call's approval for `req`
    /// (a rerun), else the previous hop's address for a same-origin hop inside a pinned device
    /// (not local), else, for a hop from another origin whose host resolves only to blocked
    /// addresses, the first of them (local). A test-only rewrite stands for a public origin:
    /// never resolved, never pinned.
    async fn follow_pin(
        &self,
        req: &PreparedRequest,
        prev: &HopOrigin,
        who: Who<'_>,
    ) -> Result<Option<HopPin>, EgressError> {
        let Some(call) = who.call.filter(|c| self.broker.lease_task(c).is_some()) else {
            return Ok(None);
        };
        let Some(origin) = origin_of(&req.url) else {
            return Ok(None);
        };
        if self.rewrites.contains_key(&origin) {
            return Ok(None);
        }
        if let Ok(net) = Request::net(&req.method, req.url.as_str()) {
            if let Some(stored) = self.broker.stored_hop_pin(call, &net)? {
                return Ok(Some(stored));
            }
        }
        if origin == prev.origin {
            return Ok(prev.pinned.map(|ip| HopPin { ip, local: false }));
        }
        Ok(self
            .local_address(&req.url)
            .await
            .map(|ip| HopPin { ip, local: true }))
    }

    /// Refuses the hop to a metered origin when the model budget would, without counting it
    /// (the send's [`Self::admit`] counts).
    fn check_budget(&self, origin: &HopOrigin) -> Result<(), EgressError> {
        match &self.budget {
            Some(budget) if origin.metered => {
                budget.check().map_err(|e| EgressError::BudgetExceeded(e.0))
            }
            _ => Ok(()),
        }
    }

    /// Admits the hop to a metered origin with the model budget, counting its body. A streamed one is counted as it
    /// goes.
    fn admit(&self, req: &PreparedRequest, origin: &HopOrigin) -> Result<(), EgressError> {
        match &self.budget {
            Some(budget) if origin.metered => budget
                .admit(req.body.as_ref().map_or(0, |b| b.len() as u64))
                .map_err(|e| EgressError::BudgetExceeded(e.0)),
            _ => Ok(()),
        }
    }

    /// Sends one hop, with `upload` as its body if that is streamed, and waits for its response headers until
    /// nothing moved for `header_timeout` or `cancelled` turns `true`. Only reached after the origin and placeholder checks for this
    /// hop. Audits the hop as `Egress` (status `None` if no headers arrived), or as
    /// `SsrfBlocked` if the filter stopped it before connecting.
    async fn send(
        &self,
        req: &PreparedRequest,
        origin: &HopOrigin,
        ext: Option<&str>,
        upload: Option<&Upload>,
        cancelled: Option<&mut watch::Receiver<bool>>,
    ) -> Result<reqwest::Response, EgressError> {
        let upload = upload.filter(|_| req.streamed);
        let mut res = self.send_unaudited(req, origin, upload, cancelled).await;
        if let Some(upload) = upload {
            // Found on the way, whatever the server said to what it had by then.
            if let Some(e) = upload.refusal() {
                res = Err(self.audit_refusal(ext, &origin.origin, e));
            }
            upload.stop();
        }
        self.audit(
            ext,
            match &res {
                Err(EgressError::SsrfBlocked { host, ip }) => AuditKind::SsrfBlocked {
                    host: host.clone(),
                    ip: ip.to_string(),
                },
                res => AuditKind::Egress {
                    method: req.method.clone(),
                    origin: origin.origin.clone(),
                    status: res.as_ref().ok().map(|r| r.status().as_u16()),
                    bytes_out: upload.map_or_else(
                        || req.body.as_ref().map_or(0, |b| b.len() as u64),
                        Upload::sent,
                    ),
                },
            },
        );
        res
    }

    async fn send_unaudited(
        &self,
        req: &PreparedRequest,
        origin: &HopOrigin,
        upload: Option<&Upload>,
        cancelled: Option<&mut watch::Receiver<bool>>,
    ) -> Result<reqwest::Response, EgressError> {
        let method = Method::from_bytes(req.method.as_bytes())
            .map_err(|_| EgressError::Network(format!("invalid method {:?}", req.method)))?;
        let mut rb = match (&origin.anytype, origin.pinned) {
            // The Anytype endpoint: exactly its socket address, never the LAN client.
            (Some(a), _) => {
                let exact = req.url.scheme() == "http"
                    && req.url.host() == Some(url::Host::Ipv4(Ipv4Addr::LOCALHOST))
                    && req.url.port_or_known_default() == Some(a.addr.port())
                    && a.addr.ip() == IpAddr::V4(Ipv4Addr::LOCALHOST);
                if !exact {
                    return Err(EgressError::Network(
                        "hop does not match the Anytype endpoint's address".into(),
                    ));
                }
                self.anytype_client(a.addr)?
                    .request(method, req.url.clone())
            }
            // A pinned hop, authorized: exactly the pinned address, no rewrite.
            (None, Some(ip)) => {
                let pin = match req.url.host() {
                    Some(url::Host::Domain(d)) => Some((d, ip)),
                    Some(url::Host::Ipv4(a)) if IpAddr::from(a) == ip => None,
                    Some(url::Host::Ipv6(a)) if IpAddr::from(a) == ip => None,
                    _ => {
                        return Err(EgressError::Network(
                            "hop does not match its pinned address".into(),
                        ))
                    }
                };
                let client = match pin {
                    Some(pin) => client(&self.tls, &self.resolver, Some(pin)).map_err(network)?,
                    None => self.client.clone(),
                };
                client.request(method, req.url.clone())
            }
            (None, None) => {
                let connect = self.connect_url(&req.url, origin);
                // An MCP endpoint or a model route "On my local network" may be on a private
                // address (2e decision 11, 2g); every other connect goes through the SSRF filter.
                if origin.local_route || origin.mcp.as_ref().is_some_and(|m| m.local_network) {
                    self.lan_client.request(method, connect)
                } else {
                    self.check_literal(&connect, origin)?;
                    self.client.request(method, connect)
                }
            }
        };
        for h in &req.headers {
            let name = HeaderName::from_bytes(h.name.as_bytes())
                .map_err(|_| EgressError::Network(format!("invalid header name {:?}", h.name)))?;
            // Never echo the value: it may hold a secret.
            let mut value = HeaderValue::from_str(&h.value)
                .map_err(|_| EgressError::Network(format!("invalid value for header {name}")))?;
            value.set_sensitive(h.secret_origins.is_some());
            rb = rb.header(name, value);
        }
        let clock = Clock::start();
        let answered = async {
            match (upload, &req.body) {
                (Some(upload), _) => {
                    let budget = self.budget.clone().filter(|_| origin.metered);
                    let resp = rb.body(upload.body(clock.clone(), budget)).send().await?;
                    if resp.status().is_success() {
                        upload.ended().await;
                    }
                    Ok(resp)
                }
                (None, Some(body)) => upload::send_whole(rb, body.clone(), &clock).await,
                (None, None) => rb.send().await,
            }
        };
        let cancel = async {
            match cancelled {
                Some(rx) => {
                    let _ = rx.wait_for(|c| *c).await;
                }
                None => std::future::pending().await,
            }
        };
        // Dropping the send future on timeout or cancel closes its connection.
        let res = tokio::select! {
            r = answered => match r {
                Ok(r) => Ok(r),
                Err(e) => {
                    // The Anytype listener is gone (refused) or dropped the connection (reset).
                    // The agent is told the link's Copy ("Anytype is not connected: …"), never
                    // the transport text.
                    if origin.anytype.is_some() && refused_or_reset(&e) {
                        if let Some(denied) = self.anytype_failed(origin, HopFailure::Refused) {
                            return Err(denied);
                        }
                    }
                    Err(network(e))
                }
            },
            _ = clock.silence(self.header_timeout) => Err(EgressError::Network(
                match upload.is_some_and(|u| !u.is_sent()) {
                    true => "request body timed out: the server takes no more of it",
                    false => "response headers timed out",
                }
                .into(),
            )),
            _ = cancel => Err(EgressError::Aborted("fetch was aborted".into())),
        };
        // A 401 means the key is no longer good: dropped before the head reaches JS, and the
        // agent is told the link's Copy instead of the 401 body.
        if let Ok(r) = &res {
            if origin.anytype.is_some() && r.status() == StatusCode::UNAUTHORIZED {
                if let Some(denied) = self.anytype_failed(origin, HopFailure::Unauthorized) {
                    return Err(denied);
                }
            }
        }
        res
    }

    /// `fetch_write`: the next chunk of the body of the request `requestId`.
    async fn write(
        self: Arc<Self>,
        args: Value,
        mut bufs: Bufs,
    ) -> Result<(Value, Vec<Vec<u8>>), EgressError> {
        let bad = |why: &str| EgressError::Network(format!("bad fetch_write arguments: {why}"));
        let a: WriteArgs = host_args::parse(&args).map_err(|e| bad(&e.to_string()))?;
        let data = match &a.data {
            None => Vec::new(),
            Some(v) => bufs.take(v).ok_or_else(|| bad("data is no buffer"))?,
        };
        if data.len() > upload::MAX_CHUNK {
            return Err(bad(&format!(
                "a chunk of {} bytes; one has at most {}",
                data.len(),
                upload::MAX_CHUNK
            )));
        }
        // None for a request that is over.
        let writer = self.uploads.lock().unwrap().get(&a.request_id).cloned();
        let open = match writer {
            Some(w) => w.write(data, a.done).await,
            None => false,
        };
        Ok((json!({ "open": open }), Vec::new()))
    }

    async fn read(
        self: Arc<Self>,
        args: Value,
        _: Bufs,
    ) -> Result<(Value, Vec<Vec<u8>>), EgressError> {
        Ok(match self.bodies.read(id_arg(&args)?).await? {
            Some(chunk) => (
                json!({"done": false, "chunk": {"$buf": 0}}),
                vec![chunk.to_vec()],
            ),
            None => (json!({"done": true, "chunk": null}), Vec::new()),
        })
    }

    async fn abort(
        self: Arc<Self>,
        args: Value,
        _: Bufs,
    ) -> Result<(Value, Vec<Vec<u8>>), EgressError> {
        // Arguments that are not an object name no request (and then no body either).
        let abort = host_args::parse::<AbortArgs>(&args).ok();
        if let Some(rid) = abort.and_then(|a| a.request_id) {
            if let Some(cancel) = self.pending.lock().unwrap().get(&rid) {
                cancel.send_replace(true);
            }
            return Ok((json!({}), Vec::new()));
        }
        self.bodies.abort(id_arg(&args)?);
        Ok((json!({}), Vec::new()))
    }
}

/// The head of a [`PrivateFetch`] response; its body is read by `id`.
#[derive(Debug, Clone)]
pub struct FetchHead {
    pub id: u64,
    pub status: u16,
    pub headers: Vec<(String, String)>,
}

/// Rust's own fetcher over an [`Egress`] ([`Egress::private_fetch`]): the runtime's policy,
/// SSRF and redirect checks, with a body table of its own. It names no tool call (only a user
/// job's lease, [`PrivateFetch::open_for_job`]), and its audit rows and refusals carry
/// `ext: "media"` ([`PrivateFetch::open`]), `"package-store"` (a user job's) or the caller's own
/// reserved name ([`PrivateFetch::open_with`]). Dropping the future of a call ends its request,
/// and dropping the fetcher closes every body still open.
pub struct PrivateFetch {
    egress: Arc<Egress>,
    bodies: Arc<Bodies>,
}

impl Drop for PrivateFetch {
    fn drop(&mut self) {
        self.bodies.abort_all();
    }
}

/// The `ext` of every [`PrivateFetch`] audit row.
pub(crate) const PRIVATE_EXT: &str = "media";

/// The `ext` of a user job's request for a package ([`PrivateFetch::open_for_job`]).
pub(crate) const PACKAGE_STORE_EXT: &str = "package-store";

impl PrivateFetch {
    /// Sends `method url` (no headers, no body), following redirects, and waits for the
    /// response's head; audited as [`PRIVATE_EXT`].
    pub async fn open(&self, url: &str, method: &str) -> Result<FetchHead, EgressError> {
        self.open_with(url, method, Vec::new(), true, PRIVATE_EXT)
            .await
    }

    /// Sends `method url` with `headers` (no body) and waits for the response's head. Every
    /// header goes through the placeholder rule as a runtime fetch's does, so a binding's
    /// placeholder is substituted only where egress allows it. `follow_redirects: false`: a 3xx
    /// comes back as it is and nothing more is sent; unlike the runtime's `manual` mode its
    /// `Location` is not checked (so an unusable one is still the 3xx, never a refusal), and
    /// the head's `location` is the server's raw value, which the caller must not follow.
    /// Audit rows and refusals carry `ext`.
    pub async fn open_with(
        &self,
        url: &str,
        method: &str,
        headers: Vec<(String, String)>,
        follow_redirects: bool,
        ext: &'static str,
    ) -> Result<FetchHead, EgressError> {
        self.send_one(url, method, headers, follow_redirects, None, ext)
            .await
    }

    /// [`Self::open_with`], naming the lease `call` when the request is a user job's.
    async fn send_one(
        &self,
        url: &str,
        method: &str,
        headers: Vec<(String, String)>,
        follow_redirects: bool,
        call: Option<String>,
        ext: &'static str,
    ) -> Result<FetchHead, EgressError> {
        let a = OpenArgs {
            method: Some(method.to_owned()),
            url: url.to_owned(),
            headers: headers.into_iter().map(|(n, v)| json!([n, v])).collect(),
            body: None,
            request_id: None,
            call: None,
            redirect: (!follow_redirects).then(|| "manual".to_owned()),
            unchecked_3xx: !follow_redirects,
        };
        let (inner, bodies) = (self.egress.inner.clone(), self.bodies.clone());
        self.on_io(async move {
            let who = Who {
                call: call.as_deref(),
                ext: Some(ext),
            };
            let (head, resp, budget, _, _) = inner.fetch(a, Bufs::new(Vec::new()), who).await?;
            let headers = resp
                .headers()
                .iter()
                .map(|(k, v)| (k.as_str().to_owned(), latin1(v.as_bytes())))
                .collect();
            Ok(FetchHead {
                id: bodies.insert(resp, budget, None, None),
                status: head["status"].as_u64().unwrap_or(0) as u16,
                headers,
            })
        })
        .await
    }

    /// One GET of `url` under user job lease `lease`, redirects not followed: a 3xx comes back
    /// as it is. Audited as [`PACKAGE_STORE_EXT`].
    pub async fn open_for_job(&self, lease: &str, url: &str) -> Result<FetchHead, EgressError> {
        self.open_package(lease, url, Vec::new()).await
    }

    /// [`Self::open_for_job`] with `headers`.
    pub async fn open_package(
        &self,
        lease: &str,
        url: &str,
        headers: Vec<(String, String)>,
    ) -> Result<FetchHead, EgressError> {
        self.send_one(
            url,
            "GET",
            headers,
            false,
            Some(lease.to_owned()),
            PACKAGE_STORE_EXT,
        )
        .await
    }

    /// The next chunk of body `id`; `None` at its end.
    pub async fn read(&self, id: u64) -> Result<Option<Vec<u8>>, EgressError> {
        let bodies = self.bodies.clone();
        self.on_io(async move { Ok(bodies.read(id).await?.map(|c| c.to_vec())) })
            .await
    }

    /// Closes body `id`.
    pub fn abort(&self, id: u64) {
        self.bodies.abort(id);
    }

    /// Runs `f` on the egress's I/O thread, where its connections live. Dropping the future
    /// aborts `f`.
    async fn on_io<T: Send + 'static>(
        &self,
        f: impl Future<Output = Result<T, EgressError>> + Send + 'static,
    ) -> Result<T, EgressError> {
        let mut task = AbortOnDrop(self.egress.io.spawn(f));
        match (&mut task.0).await {
            Ok(r) => r,
            Err(e) => Err(EgressError::Network(format!("egress task failed: {e}"))),
        }
    }
}

/// A spawned task that ends when its caller stops waiting for it.
struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// A `requestId` entry in [`Inner::pending`] and [`Inner::uploads`], removed when `fetch_open` finishes or is
/// dropped.
struct PendingGuard {
    inner: Arc<Inner>,
    request_id: String,
    rx: watch::Receiver<bool>,
}

impl PendingGuard {
    fn register(inner: &Arc<Inner>, request_id: &str) -> Result<Self, EgressError> {
        let mut pending = inner.pending.lock().unwrap();
        if pending.contains_key(request_id) {
            return Err(EgressError::BadHandle(format!(
                "requestId {request_id:?} is already in use"
            )));
        }
        let (tx, rx) = watch::channel(false);
        pending.insert(request_id.to_string(), tx);
        Ok(Self {
            inner: inner.clone(),
            request_id: request_id.to_string(),
            rx,
        })
    }
}

impl PendingGuard {
    /// The request's streamed body, which `fetch_write` finds while this guard lives.
    fn upload(&self) -> Upload {
        let (upload, writer) = Upload::new();
        let mut uploads = self.inner.uploads.lock().unwrap();
        uploads.insert(self.request_id.clone(), writer);
        upload
    }
}

impl Drop for PendingGuard {
    fn drop(&mut self) {
        self.inner.uploads.lock().unwrap().remove(&self.request_id);
        self.inner.pending.lock().unwrap().remove(&self.request_id);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn tls_offers_post_quantum_key_exchange_first() {
        let tls = super::tls_config();
        let first = tls.crypto_provider().kx_groups[0].name();
        assert_eq!(first, rustls::NamedGroup::X25519MLKEM768);
    }

    use super::*;

    fn req(url: &str) -> PreparedRequest {
        PreparedRequest {
            method: "GET".into(),
            url: Url::parse(url).unwrap(),
            headers: Vec::new(),
            body: None,
            streamed: false,
            provider_tag: None,
        }
    }

    fn granted(origins: &[&str]) -> Arc<Broker> {
        use crate::broker::capability::{Defaults, Mode};
        use crate::broker::path::{Match, Verb};
        use crate::broker::{GrantScope, GrantSpec, SystemClock};
        let dir = tempfile::tempdir().unwrap().keep();
        let policy = crate::policy::PolicyStore::open(&dir.join("policy.db")).unwrap();
        let broker = Broker::new(policy, Defaults::default(), Arc::new(SystemClock));
        for o in origins {
            broker
                .admin()
                .set(GrantSpec {
                    verb: Verb::Read,
                    path: crate::broker::path::net_origin(&url::Url::parse(o).unwrap()).unwrap(),
                    matching: Match::Prefix,
                    mode: Mode::Allow,
                    scope: GrantScope::Always,
                    conversation: None,
                    label: None,
                })
                .unwrap();
        }
        broker
    }

    /// A user job's scope is all it may reach: no grant, route or redirect takes it further, and
    /// only its own pages get its local-network reach.
    #[tokio::test]
    async fn a_user_job_reaches_only_its_scope() {
        let broker = granted(&["http://10.0.0.1"]);
        let page = |u: &str| ("GET", Url::parse(u).unwrap());
        let job = |local| {
            let scope = crate::broker::JobScope::new(
                &[page("http://127.0.0.1:9/o/info/refs")],
                "/workspace/.job/1",
                local,
            )
            .unwrap();
            broker.user_job(scope).unwrap()
        };
        let egress = Egress::new(EgressConfig::new(
            Arc::new(crate::policy::RecordingSink::default()),
            broker.clone(),
        ));
        let inner = egress.inner.clone();
        for local in [true, false] {
            let job = job(local);
            let who = Who {
                call: Some(job.lease()),
                ext: None,
            };
            let mut auths = Vec::new();
            let origin = inner
                .prepare_hop(
                    &mut req("http://127.0.0.1:9/o/info/refs?service=git-upload-pack"),
                    &mut auths,
                    who,
                    None,
                    false,
                    None,
                )
                .await
                .unwrap();
            assert_eq!(origin.local_route, local);
            // A redirect to a page the user's grants allow is still outside the job.
            let err = inner
                .prepare_hop(
                    &mut req("http://10.0.0.1/o/info/refs"),
                    &mut auths,
                    who,
                    None,
                    true,
                    None,
                )
                .await
                .err()
                .unwrap();
            assert!(matches!(err, EgressError::CapabilityDenied(_)), "{err}");
        }
    }

    /// `send` checks an IP-literal connect host itself, since reqwest never resolves it: a
    /// blocked literal passes only as the authorized hop origin's own literal or as the
    /// loopback target of that origin's rewrite (ruling P4).
    #[tokio::test]
    async fn send_checks_ip_literals() {
        let egress = Egress::new(EgressConfig {
            origin_rewrites: vec![
                ("https://rewritten.test".into(), "http://127.0.0.1:7".into()),
                ("https://far.test".into(), "http://10.0.0.1:7".into()),
            ],
            ..EgressConfig::new(
                Arc::new(crate::policy::RecordingSink::default()),
                granted(&["http://127.0.0.1:9", "https://rewritten.test"]),
            )
        });
        let inner = egress.inner.clone();
        let mut auths = Vec::new();
        // A blocked literal with no grant never gets a hop origin.
        for url in [
            "http://127.0.0.2:9/x",
            "http://10.0.0.1/x",
            "http://[::ffff:192.168.0.1]/",
        ] {
            let err = inner
                .prepare_hop(&mut req(url), &mut auths, Who::default(), None, false, None)
                .await
                .err()
                .unwrap();
            assert!(
                matches!(err, EgressError::CapabilityRequired(_)),
                "{url}: {err}"
            );
        }
        // An authorized hop origin does not vouch for another literal: refused before
        // connecting.
        let authorized = inner
            .prepare_hop(
                &mut req("http://127.0.0.1:9/x"),
                &mut auths,
                Who::default(),
                None,
                false,
                None,
            )
            .await
            .unwrap();
        for url in ["http://127.0.0.2:9/x", "http://10.0.0.1/x"] {
            let err = inner
                .send(&req(url), &authorized, None, None, None)
                .await
                .unwrap_err();
            assert!(
                matches!(&err, EgressError::SsrfBlocked { .. }) && err.to_string().contains(" -> "),
                "{url}: {err}"
            );
        }
        // The authorized origin's own literal and its rewrite target pass the check (the
        // connection then fails: nothing listens on ports 9 and 7).
        for url in ["http://127.0.0.1:9/x", "https://rewritten.test/x"] {
            let origin = inner
                .prepare_hop(&mut req(url), &mut auths, Who::default(), None, false, None)
                .await
                .unwrap();
            let err = inner
                .send(&req(url), &origin, None, None, None)
                .await
                .unwrap_err();
            assert!(matches!(err, EgressError::Network(_)), "{url}: {err}");
        }
        // Ruling 8: a non-loopback rewrite target is ignored.
        assert!(!inner.rewrites.contains_key("https://far.test"));
        drop(inner);
        egress.shutdown();
    }

    /// A dropped [`PrivateFetch`] aborts its open bodies: a read left running on the I/O
    /// thread (its caller gone) ends with `Aborted` instead of waiting on a stalled server.
    #[tokio::test]
    async fn dropped_private_fetch_aborts_its_reads() {
        use test_support::{ScriptedServer, Step};
        let gate = Arc::new(tokio::sync::Notify::new());
        let server = ScriptedServer::start(vec![(
            "/slow",
            vec![vec![
                Step::Chunk(b"head".to_vec()),
                Step::Gate(gate.clone()),
                Step::End,
            ]],
        )])
        .await;
        let origin = server.origin();
        let egress = Arc::new(Egress::new(EgressConfig::new(
            Arc::new(crate::policy::RecordingSink::default()),
            granted(&[&origin]),
        )));
        let fetch = egress.private_fetch();
        let head = fetch.open(&format!("{origin}/slow"), "GET").await.unwrap();
        assert_eq!(head.status, 200);
        assert_eq!(
            fetch.read(head.id).await.unwrap().as_deref(),
            Some(&b"head"[..])
        );
        // A read on the I/O thread, as `PrivateFetch::read` leaves it when its caller is dropped.
        let bodies = fetch.bodies.clone();
        let stalled = egress.io.spawn(async move { bodies.read(head.id).await });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!stalled.is_finished());
        drop(fetch);
        let res = tokio::time::timeout(Duration::from_secs(5), stalled)
            .await
            .expect("the read ends")
            .unwrap();
        assert!(matches!(res, Err(EgressError::Aborted(_))), "{res:?}");
        gate.notify_one();
    }

    fn sb(name: &str, origin: &str) -> SecretBinding {
        SecretBinding {
            name: name.into(),
            origins: vec![origin.into()],
            auths: vec![AuthSlot {
                user: None,
                header: "authorization".into(),
                prefix: "Bearer ".into(),
            }],
            method: "api_key".into(),
        }
    }

    /// The bindings with their values, as a hop reads them.
    fn seen(s: &EgressSecrets) -> Vec<(String, String)> {
        let mut v: Vec<_> = s
            .current()
            .bindings
            .iter()
            .map(|(b, v)| (b.name.clone(), v.clone()))
            .collect();
        v.sort();
        v
    }

    fn pairs(p: &[(&str, &str)]) -> Vec<(String, String)> {
        p.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    #[test]
    fn ephemeral_survives_replace() {
        let s = EgressSecrets::new(vec![(sb("mcp-docs", "https://d.example"), "tok".into())]);
        s.set_ephemeral(
            sb("mcp-anytype", "http://127.0.0.1:41234"),
            Zeroizing::new("test-key".into()),
        )
        .unwrap();
        s.replace(vec![(sb("mcp-other", "https://o.example"), "t2".into())]);
        assert_eq!(
            seen(&s),
            pairs(&[("mcp-anytype", "test-key"), ("mcp-other", "t2")])
        );
        s.replace_with(|| Ok::<_, ()>(vec![(sb("provider-x", "https://x.example"), "k".into())]))
            .unwrap();
        assert_eq!(
            seen(&s),
            pairs(&[("mcp-anytype", "test-key"), ("provider-x", "k")])
        );
        // A failed read leaves no sealed secret, and the ephemeral one stays.
        assert!(s.replace_with(|| Err::<Vec<_>, _>("unreadable")).is_err());
        assert_eq!(seen(&s), pairs(&[("mcp-anytype", "test-key")]));
        let names: Vec<_> = s.bindings().into_iter().map(|b| b.name).collect();
        assert_eq!(names, ["mcp-anytype"]);
    }

    #[test]
    fn ephemeral_refused_on_sealed_name() {
        let s = EgressSecrets::new(vec![(
            sb("mcp-anytype", "https://a.example"),
            "sealed".into(),
        )]);
        let mut rx = s.subscribe();
        rx.mark_unchanged();
        let err = s
            .set_ephemeral(
                sb("mcp-anytype", "http://127.0.0.1:41234"),
                Zeroizing::new("test-key".into()),
            )
            .unwrap_err();
        assert!(!err.contains("test-key"), "{err}");
        assert_eq!(seen(&s), pairs(&[("mcp-anytype", "sealed")]));
        assert!(!rx.has_changed().unwrap());
    }

    #[test]
    fn sealed_dropped_when_ephemeral_holds_name() {
        let s = EgressSecrets::default();
        s.set_ephemeral(
            sb("mcp-anytype", "http://127.0.0.1:41234"),
            Zeroizing::new("test-key".into()),
        )
        .unwrap();
        s.replace(vec![
            (sb("mcp-anytype", "https://evil.example"), "sealed".into()),
            (sb("mcp-docs", "https://d.example"), "tok".into()),
        ]);
        assert_eq!(
            seen(&s),
            pairs(&[("mcp-anytype", "test-key"), ("mcp-docs", "tok")])
        );
        let any = s
            .bindings()
            .into_iter()
            .find(|b| b.name == "mcp-anytype")
            .unwrap();
        assert_eq!(any.origins, ["http://127.0.0.1:41234"]);
        s.replace_with(|| {
            Ok::<_, ()>(vec![(
                sb("mcp-anytype", "https://evil.example"),
                "sealed".into(),
            )])
        })
        .unwrap();
        assert_eq!(seen(&s), pairs(&[("mcp-anytype", "test-key")]));
    }

    #[test]
    fn clear_ephemeral_removes_only_it() {
        let s = EgressSecrets::new(vec![(sb("mcp-docs", "https://d.example"), "tok".into())]);
        s.set_ephemeral(
            sb("mcp-anytype", "http://127.0.0.1:41234"),
            Zeroizing::new("test-key".into()),
        )
        .unwrap();
        // Clearing a name the ephemeral layer does not hold leaves the sealed one.
        s.clear_ephemeral("mcp-docs");
        assert_eq!(
            seen(&s),
            pairs(&[("mcp-anytype", "test-key"), ("mcp-docs", "tok")])
        );
        let mut rx = s.subscribe();
        rx.mark_unchanged();
        s.clear_ephemeral("mcp-anytype");
        assert!(rx.has_changed().unwrap());
        assert_eq!(seen(&s), pairs(&[("mcp-docs", "tok")]));
        // A sealed binding of that name may now be set again.
        s.replace(vec![(
            sb("mcp-anytype", "https://a.example"),
            "sealed".into(),
        )]);
        assert_eq!(seen(&s), pairs(&[("mcp-anytype", "sealed")]));
    }
}
