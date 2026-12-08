//! The Anytype link: one server's connection state, its memory-only key and its reconnects
//! (`DESIGN` "Connection state machine", "Loss and reconnect").
//!
//! Locking (preflight F7): the link's lock is short and is never held across an
//! [`AnytypeHost`] call. The host may call [`AnytypeLink::lost`] on the thread a connect waits
//! on, so `lost` and [`AnytypeLink::hop_failed`] only bump the generation, drop the key and
//! endpoint under the lock, and send to the link's task.
//!
//! Publishing (Task 4): every change of the installed endpoint is handed to [`McpState`]
//! ([`McpState::set_anytype`]), and then, while attached, to the [`AnytypeHook`] (the running
//! agent tells its runtime). Both happen after the link's lock is released, in order, under a
//! separate lock that is never held across a host call either.
//!
//! Generations: every change that makes a connect in flight meaningless (a store change, a
//! loss, a detach) bumps [`AnytypeLink`]'s generation first. A connect's result is applied only
//! if the generation is the one it started under (Review Focus 1); a late result installs
//! nothing.
//!
//! Egress (Task 5): a hop to the endpoint carries the [`AnytypeLink::ticket`] it was readied
//! under, and its loss signal ([`AnytypeLink::hop_failed`]) is ignored unless that ticket is
//! still the installed one, so a slow hop to an old endpoint never drops a fresh key. Before an
//! `initialize`, egress awaits [`AnytypeLink::check_port`]: one connect, single flight with any
//! other, whose new port or key replaces the endpoint and refuses that hop.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use sha2::{Digest, Sha256};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

use super::{
    code, decode_found, endpoint_addr, secret_binding, AnytypeFound, AnytypeHost, AnytypeReply,
    BACKOFF_MS, CONNECT_TIMEOUT_MS, MAX_TRIES, PORT_CHECK_TIMEOUT_MS,
};
use crate::egress::{EgressError, EgressSecrets};
use crate::mcp::{secret_name, AnytypeTier, McpState};

/// Where an Anytype server's connection is. Only the link writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnytypeState {
    /// Not bound: no runtime, or the server is off.
    Idle,
    /// A connect is in flight.
    Connecting,
    /// The key and the endpoint are installed.
    Ready { port: u16, generation: u64 },
    /// The key was dropped and try `attempt` of a reconnect is scheduled.
    Reconnecting { attempt: u32 },
    /// Anytype has not allowed PiDroid (`APPROVAL_REQUIRED`).
    ApprovalNeeded,
    /// Anytype has no account signed in (`NOT_LOGGED_IN`).
    NotSignedIn,
    /// No bridge app with the stored package is installed.
    NotInstalled,
    /// The stored package offers the bridge but matches no trusted certificate.
    Untrusted,
    /// The connect failed with `code`, and no retry is left.
    Failed { code: i32 },
}

impl AnytypeState {
    /// The state's name (Caps, `anytype_state`).
    pub fn name(&self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Connecting => "connecting",
            Self::Ready { .. } => "ready",
            Self::Reconnecting { .. } => "reconnecting",
            Self::ApprovalNeeded => "approval-needed",
            Self::NotSignedIn => "not-signed-in",
            Self::NotInstalled => "not-installed",
            Self::Untrusted => "untrusted",
            Self::Failed { .. } => "failed",
        }
    }

    /// The line Settings shows and the agent is told (Copy).
    pub fn line(&self) -> String {
        match self {
            Self::Idle => "Not connected".into(),
            Self::Connecting => "Connecting…".into(),
            Self::Ready { .. } => "Connected".into(),
            Self::Reconnecting { .. } => "Reconnecting…".into(),
            Self::ApprovalNeeded => "Anytype has not allowed PiDroid yet.".into(),
            Self::NotSignedIn => "Open Anytype and sign in, then tap Reconnect.".into(),
            Self::NotInstalled => "Anytype with connected apps is not installed. PiDroid works with Anytype builds that include the connected-apps bridge (Android 15 or newer).".into(),
            Self::Untrusted => "An app that offers the Anytype bridge is installed, but it is not signed by a build PiDroid trusts, so PiDroid will not connect to it.".into(),
            Self::Failed { code } => {
                format!("Anytype could not connect ({}). Tap Reconnect.", code_name(*code))
            }
        }
    }

    /// What the agent is told while the server is in this state (Copy, "Agent, not
    /// connected"): `Anytype is not connected: <line without its final period>. Ask the user to
    /// check Settings → MCP servers.` A line ending in `…` keeps it and gets no period
    /// ("Reconnecting… Ask the user …"). `Ready` (a hop to an endpoint that has just moved) is
    /// told as `Reconnecting`: never "not connected: Connected".
    pub fn agent_text(&self) -> String {
        if matches!(self, Self::Ready { .. }) {
            return Self::Reconnecting { attempt: 1 }.agent_text();
        }
        let line = self.line();
        let line = line.strip_suffix('.').unwrap_or(&line);
        let stop = if line.ends_with('…') { "" } else { "." };
        format!(
            "Anytype is not connected: {line}{stop} Ask the user to check Settings → MCP servers."
        )
    }
}

/// The refusal of a hop that reached Anytype while it is not usable: `CapabilityDenied` with
/// [`AnytypeState::agent_text`].
pub fn not_connected(st: &AnytypeState) -> EgressError {
    EgressError::CapabilityDenied(st.agent_text())
}

/// A connect code as the Failed line names it.
fn code_name(c: i32) -> String {
    match c {
        code::NOT_LOGGED_IN => "NOT_LOGGED_IN".into(),
        code::START_FAILED => "START_FAILED".into(),
        code::API_FAILED => "API_FAILED".into(),
        code::INTERNAL => "INTERNAL".into(),
        n => format!("code {n}"),
    }
}

/// The Anytype server of the store, as the link needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnytypeServer {
    pub name: String,
    pub package: String,
    pub tier: AnytypeTier,
    pub on: bool,
}

impl AnytypeServer {
    /// The Anytype server among `servers` (the store's), if any.
    pub fn of_store(servers: &[crate::mcp::McpServer]) -> Option<Self> {
        servers.iter().find_map(|s| match &s.auth {
            Some(crate::mcp::McpAuth::Anytype { package, tier }) => Some(Self {
                name: s.name.clone(),
                package: package.clone(),
                tier: *tier,
                on: s.on,
            }),
            _ => None,
        })
    }
}

/// How a hop to the Anytype endpoint showed that the key or the listener is gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HopFailure {
    /// The endpoint answered 401.
    Unauthorized,
    /// The connection was refused or reset.
    Refused,
}

/// What the link tells the running agent (set by [`AnytypeLink::attach_with`]).
pub trait AnytypeHook: Send + Sync {
    /// The endpoint was installed, moved or dropped; [`McpState`] already holds it.
    fn endpoint_changed(&self);
    /// Server `server` reached `Ready`.
    fn ready(&self, server: &str);
    /// Server `server` was `Ready` since the runtime started, and a reconnect then found
    /// `APPROVAL_REQUIRED` (the user revoked PiDroid in Anytype).
    fn approval_revoked(&self, server: &str);
}

/// What [`AnytypeLink::publish`] hands to the hook.
enum Event {
    Ready(String),
    Revoked(String),
}

/// What [`McpState`] was last given.
#[derive(Default)]
struct Published {
    server: Option<String>,
    endpoint: Option<(SocketAddr, AnytypeTier)>,
}

/// What the link's task is asked to do.
enum Cmd {
    /// Connect now (runtime start, a store change), retrying on the backoff.
    Connect,
    /// The key was dropped: reconnect on the backoff.
    Lost,
    /// `tries` connects already failed (a Settings connect): continue on the backoff.
    Backoff { tries: u32 },
}

/// While the runtime runs: where the key goes, and the task that reconnects.
struct Attached {
    secrets: EgressSecrets,
    rt: tokio::runtime::Handle,
    tx: mpsc::UnboundedSender<Cmd>,
    task: JoinHandle<()>,
}

/// A connect's outcome, shared by everyone waiting on its flight.
#[derive(Clone)]
struct Settled {
    state: AnytypeState,
    /// The code of a failure that the backoff retries; `None`: the run ends.
    retry: Option<i32>,
}

struct Inner {
    server: Option<AnytypeServer>,
    state: AnytypeState,
    attached: Option<Attached>,
    /// The installed endpoint, and the name of the key's ephemeral binding.
    installed: Option<(SocketAddr, AnytypeTier)>,
    key_name: Option<String>,
    /// The SHA-256 of the installed key: a port check compares keys without a second copy.
    key_digest: Option<[u8; 32]>,
    /// Counts installs that change the endpoint or key (or follow a drop): with the address, a
    /// hop's [`AnytypeLink::ticket`] and the runtime entry's `install`. A reinstall at the same
    /// address after a loss, or with a new key, is a new ticket; a port check that finds both
    /// unchanged is not.
    installs: u64,
    /// The key was replaced at the same address: [`AnytypeLink::publish`] drops the endpoint
    /// and installs it again, so the runtime is told and the server starts a new generation.
    republish: bool,
    last_addr: Option<SocketAddr>,
    /// The connect in flight: the generation it started under, and its outcome once known.
    flight: Option<(u64, watch::Receiver<Option<Settled>>)>,
    /// The running agent's hook, while attached.
    hook: Option<Weak<dyn AnytypeHook>>,
    /// The server was `Ready` since the runtime started (or since it last changed).
    was_ready: bool,
    /// What the hook is told next ([`AnytypeLink::publish`]).
    events: Vec<Event>,
}

/// One Anytype server's link to the bridge.
pub struct AnytypeLink {
    me: Weak<Self>,
    host: Option<Arc<dyn AnytypeHost>>,
    /// Where the endpoint is installed ([`McpState::set_anytype`]).
    mcp: Arc<McpState>,
    pins: Vec<String>,
    generation: AtomicU64,
    inner: Mutex<Inner>,
    /// Held by [`Self::publish`] from its read of the link to the hook calls; taken before
    /// `inner`, never while `inner` is held.
    published: Mutex<Published>,
    changes: watch::Sender<u64>,
}

/// No key: the server, the state and the endpoint only.
impl std::fmt::Debug for AnytypeLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let g = self.lock();
        f.debug_struct("AnytypeLink")
            .field("server", &g.server)
            .field("state", &g.state)
            .field("installed", &g.installed)
            .field("attached", &g.attached.is_some())
            .field("generation", &self.generation.load(Ordering::SeqCst))
            .finish_non_exhaustive()
    }
}

impl AnytypeLink {
    /// A link with no server. `host` is `None` where no bridge exists (desktop): a connect then
    /// finds nothing installed. `pins` are passed to every find ([`super::trusted_certs`]).
    pub fn new(
        host: Option<Arc<dyn AnytypeHost>>,
        mcp: Arc<McpState>,
        pins: Vec<String>,
    ) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            me: me.clone(),
            host,
            mcp,
            pins,
            generation: AtomicU64::new(0),
            inner: Mutex::new(Inner {
                server: None,
                state: AnytypeState::Idle,
                attached: None,
                installed: None,
                key_name: None,
                key_digest: None,
                installs: 0,
                republish: false,
                last_addr: None,
                flight: None,
                hook: None,
                was_ready: false,
                events: Vec::new(),
            }),
            published: Mutex::default(),
            changes: watch::Sender::new(0),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn bump(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Sets the state. Leaving `Ready` for any other state drops the key and the endpoint
    /// first (fix round 1, I1): only `Ready` holds them. Callers [`Self::publish`] afterwards.
    fn set_state(&self, g: &mut Inner, st: AnytypeState) {
        if !matches!(st, AnytypeState::Ready { .. }) {
            self.drop_key(g);
        }
        if g.state != st {
            log::info!("anytype: {} -> {}", g.state.name(), st.name());
            if let Some(name) = g.server.as_ref().map(|s| s.name.clone()) {
                match st {
                    AnytypeState::Ready { .. } => {
                        g.was_ready = true;
                        g.events.push(Event::Ready(name));
                    }
                    AnytypeState::ApprovalNeeded if g.attached.is_some() && g.was_ready => {
                        g.events.push(Event::Revoked(name));
                    }
                    _ => {}
                }
            }
            g.state = st;
            self.changes.send_modify(|n| *n += 1);
        }
    }

    /// Hands the installed endpoint to [`McpState`] when it changed, then tells the hook (the
    /// endpoint and the queued events). Called with no lock held, after every change.
    fn publish(&self) {
        let mut p = self.published.lock().unwrap_or_else(|e| e.into_inner());
        let (name, endpoint, events, hook, republish) = {
            let mut g = self.lock();
            let name = g.server.as_ref().map(|s| s.name.clone());
            let events = std::mem::take(&mut g.events);
            let republish = std::mem::take(&mut g.republish);
            (name, g.installed, events, g.hook.clone(), republish)
        };
        let mut moved = false;
        // A new key at the same address: the old endpoint goes first, then the new one.
        if republish && p.server == name && p.endpoint.is_some() && p.endpoint == endpoint {
            if let Some(server) = &p.server {
                self.mcp.set_anytype(server, None);
            }
            p.endpoint = None;
        }
        if p.server != name {
            if let Some(old) = p.server.take() {
                if p.endpoint.take().is_some() {
                    self.mcp.set_anytype(&old, None);
                    moved = true;
                }
            }
            p.server = name;
        }
        if let Some(server) = p.server.clone() {
            if p.endpoint != endpoint {
                self.mcp.set_anytype(&server, endpoint);
                p.endpoint = endpoint;
                moved = true;
            }
        }
        let Some(hook) = hook.and_then(|h| h.upgrade()) else {
            return;
        };
        if moved {
            hook.endpoint_changed();
        }
        for e in events {
            match e {
                Event::Ready(s) => hook.ready(&s),
                Event::Revoked(s) => hook.approval_revoked(&s),
            }
        }
    }

    /// Drops the key and the endpoint.
    fn drop_key(&self, g: &mut Inner) {
        g.key_digest = None;
        if let Some(name) = g.key_name.take() {
            if let Some(a) = &g.attached {
                a.secrets.clear_ephemeral(&name);
            }
        }
        if g.installed.take().is_some() {
            self.changes.send_modify(|n| *n += 1);
        }
    }

    /// Unbinds `package` on a blocking thread (on `rt` when given, else the current runtime;
    /// inline only outside any runtime).
    fn close_later(&self, package: String, rt: Option<tokio::runtime::Handle>) {
        let Some(host) = self.host.clone() else {
            return;
        };
        match rt.or_else(|| tokio::runtime::Handle::try_current().ok()) {
            Some(rt) => {
                rt.spawn_blocking(move || host.close(&package));
            }
            None => host.close(&package),
        }
    }

    /// Takes the store's Anytype server (`None`: there is none). A change of server, package,
    /// tier or on drops the key and endpoint and makes any connect in flight meaningless; while
    /// attached and on, a new connect starts.
    pub fn configure(&self, server: Option<AnytypeServer>) {
        let close = {
            let mut g = self.lock();
            if g.server == server {
                return;
            }
            self.bump();
            self.drop_key(&mut g);
            let old_bound = g
                .server
                .as_ref()
                .filter(|s| s.on)
                .map(|s| s.package.clone());
            let new_on = server.as_ref().filter(|s| s.on).map(|s| s.package.clone());
            let close = old_bound
                .filter(|p| new_on.as_deref() != Some(p.as_str()) || g.attached.is_none())
                .filter(|_| g.attached.is_some() || g.flight.is_some())
                .map(|p| (p, g.attached.as_ref().map(|a| a.rt.clone())));
            g.server = server;
            g.was_ready = false;
            match (&g.attached, new_on) {
                (Some(a), Some(_)) => {
                    let _ = a.tx.send(Cmd::Connect);
                    self.set_state(&mut g, AnytypeState::Connecting);
                }
                _ => self.set_state(&mut g, AnytypeState::Idle),
            }
            close
        };
        self.publish();
        if let Some((pkg, rt)) = close {
            self.close_later(pkg, rt);
        }
    }

    /// [`Self::attach_with`] with no hook.
    pub fn attach(&self, secrets: EgressSecrets) {
        self.attach_with(secrets, None);
    }

    /// The runtime started: the key may go to `secrets`, and `hook` is told of each change.
    /// Starts a connect in the background when the server is on. A no-op while attached
    /// (preflight F5: a runtime restart keeps the link as it is).
    ///
    /// A connect in flight (a Settings action, started unattached) is made stale: its result
    /// would settle without the backoff, so the reconnect task waits it out and starts its own.
    pub fn attach_with(&self, secrets: EgressSecrets, hook: Option<Weak<dyn AnytypeHook>>) {
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            log::error!("anytype: attach outside a runtime");
            return;
        };
        let mut g = self.lock();
        if g.attached.is_some() {
            return;
        }
        self.bump();
        g.hook = hook;
        g.was_ready = false;
        let (tx, rx) = mpsc::unbounded_channel();
        let task = rt.spawn(run_loop(self.me.clone(), rx));
        if g.server.as_ref().is_some_and(|s| s.on) {
            let _ = tx.send(Cmd::Connect);
            self.set_state(&mut g, AnytypeState::Connecting);
        }
        g.attached = Some(Attached {
            secrets,
            rt,
            tx,
            task,
        });
    }

    /// Whether the runtime is attached.
    pub fn attached(&self) -> bool {
        self.lock().attached.is_some()
    }

    /// The runtime stopped: stops the reconnects, drops the key and the endpoint, unbinds and
    /// sets `Idle`.
    pub fn detach(&self) {
        let (att, pkg) = {
            let mut g = self.lock();
            if g.attached.is_none() {
                return;
            }
            self.bump();
            self.drop_key(&mut g);
            let att = g.attached.take().expect("attached");
            g.hook = None;
            g.was_ready = false;
            self.set_state(&mut g, AnytypeState::Idle);
            g.events.clear();
            let pkg = g
                .server
                .as_ref()
                .filter(|s| s.on)
                .map(|s| s.package.clone());
            (att, pkg)
        };
        att.task.abort();
        self.publish();
        if let Some(pkg) = pkg {
            self.close_later(pkg, Some(att.rt.clone()));
        }
    }

    /// The installed bridge apps. A host failure or a refused answer counts as nothing found.
    pub async fn find(&self) -> AnytypeFound {
        let Some(host) = self.host.clone() else {
            return AnytypeFound::default();
        };
        let pins = self.pins.clone();
        let res = tokio::task::spawn_blocking(move || {
            let json = serde_json::to_string(&pins).expect("pins serialize");
            host.find(&json).and_then(|a| decode_found(&a, &pins))
        })
        .await;
        match res {
            Ok(Ok(found)) => found,
            Ok(Err(e)) => {
                log::warn!("anytype: find failed: {e}");
                AnytypeFound::default()
            }
            Err(e) => {
                log::warn!("anytype: find did not finish: {e}");
                AnytypeFound::default()
            }
        }
    }

    /// Connects now (a Settings action, or a connect while attached) and returns the state it
    /// ends in. Joins a connect already in flight (single flight).
    pub async fn connect_now(&self) -> AnytypeState {
        let attached = self.lock().attached.is_some();
        let (settled, started) = self
            .attempt(
                true,
                attached.then_some(AnytypeState::Reconnecting { attempt: 2 }),
            )
            .await;
        if started && settled.retry.is_some() {
            if let Some(a) = &self.lock().attached {
                let _ = a.tx.send(Cmd::Backoff { tries: 1 });
            }
        }
        settled.state
    }

    /// The bridge app `package` lost its binding: drops the key and the endpoint, then
    /// reconnects on the backoff. Never waits on a connect (F7).
    pub fn lost(&self, package: &str) {
        {
            let mut g = self.lock();
            if !g
                .server
                .as_ref()
                .is_some_and(|s| s.on && s.package == package)
            {
                return;
            }
            self.drop_after_loss(&mut g);
        }
        self.publish();
    }

    /// A hop to server `server`'s endpoint, readied under `ticket` ([`Self::ticket`]), failed as
    /// `why`: as [`Self::lost`]. Ignored unless `ticket` is still the installed one (Task 3
    /// review): a slow hop to an old endpoint, or to the same port before a reconnect, failing
    /// after the reconnect leaves the fresh key and the backoff alone; so does any failure while
    /// nothing is installed.
    ///
    /// Returns what the failed hop is refused with: [`not_connected`] in the state the link is in
    /// right after (read under the same lock, so a fast reconnect cannot make it "Connected").
    pub fn hop_failed(
        &self,
        server: &str,
        ticket: (SocketAddr, u64),
        why: HopFailure,
    ) -> EgressError {
        let denied = {
            let mut g = self.lock();
            if !g.server.as_ref().is_some_and(|s| s.on && s.name == server) {
                return not_connected(&g.state);
            }
            if Self::ticket_of(&g) != Some(ticket) {
                log::info!("anytype: a stale endpoint hop failed ({why:?}); ignored");
                return not_connected(&g.state);
            }
            log::info!("anytype: endpoint hop failed: {why:?}");
            self.drop_after_loss(&mut g);
            not_connected(&g.state)
        };
        self.publish();
        denied
    }

    /// The installed endpoint's address and the number of the key install, while `Ready`: what
    /// a hop to it is readied under ([`Self::hop_failed`]). Any reinstall, even at the same
    /// address with a new key, is a new ticket.
    pub fn ticket(&self) -> Option<(SocketAddr, u64)> {
        Self::ticket_of(&self.lock())
    }

    fn ticket_of(g: &Inner) -> Option<(SocketAddr, u64)> {
        match (&g.state, g.installed) {
            (AnytypeState::Ready { .. }, Some((addr, _))) => Some((addr, g.installs)),
            _ => None,
        }
    }

    /// What a hop to the endpoint address, or to the last one, is refused with while the link
    /// is not `Ready` (Decision 11): [`not_connected`] in the current state.
    pub fn not_connected(&self) -> EgressError {
        not_connected(&self.lock().state)
    }

    /// The port check before an `initialize` hop to server `server`'s endpoint (`DESIGN` "Loss
    /// and reconnect" item 4): one connect, single flight with any connect, given
    /// [`PORT_CHECK_TIMEOUT_MS`].
    /// - The same address and key: `Ok`, and the hop goes.
    /// - A new port or key: the old endpoint and key are replaced by the new ones, the runtime
    ///   is told (`mcpChanged`), and the hop is refused with the "Reconnecting…" text.
    /// - A failing code: its state transition (a retried one continues on the backoff), and the
    ///   hop is refused with the new state's text.
    /// - A timeout counts as a loss (Decision 9): the key is dropped, a reconnect starts, and the
    ///   hop is refused with the "Reconnecting…" text.
    ///
    /// Refused with the current state's text when the link is not `Ready` for `server`.
    pub async fn check_port(&self, server: &str) -> Result<(), EgressError> {
        let before = {
            let g = self.lock();
            let ours =
                g.attached.is_some() && g.server.as_ref().is_some_and(|s| s.on && s.name == server);
            match (Self::ticket_of(&g), g.key_digest) {
                (Some((addr, _)), Some(digest)) if ours => (addr, digest),
                _ => return Err(not_connected(&g.state)),
            }
        };
        let reconnecting = || not_connected(&AnytypeState::Reconnecting { attempt: 1 });
        let check = self.attempt(false, Some(AnytypeState::Reconnecting { attempt: 2 }));
        let timeout = Duration::from_millis(PORT_CHECK_TIMEOUT_MS);
        let settled = match tokio::time::timeout(timeout, check).await {
            Ok((settled, started)) => {
                if started && settled.retry.is_some() {
                    if let Some(a) = &self.lock().attached {
                        let _ = a.tx.send(Cmd::Backoff { tries: 1 });
                    }
                }
                settled
            }
            Err(_) => {
                log::warn!("anytype: the port check timed out");
                {
                    let mut g = self.lock();
                    let unchanged = g.key_digest == Some(before.1)
                        && Self::ticket_of(&g).is_some_and(|(addr, _)| addr == before.0);
                    if unchanged {
                        self.drop_after_loss(&mut g);
                    }
                }
                self.publish();
                return Err(reconnecting());
            }
        };
        let g = self.lock();
        match Self::ticket_of(&g) {
            Some((addr, _)) if addr == before.0 && g.key_digest == Some(before.1) => Ok(()),
            Some(_) => Err(reconnecting()),
            None => Err(not_connected(&settled.state)),
        }
    }

    fn drop_after_loss(&self, g: &mut Inner) {
        if g.attached.is_none() {
            return;
        }
        self.bump();
        self.drop_key(g);
        if let Some(a) = &g.attached {
            let _ = a.tx.send(Cmd::Lost);
        }
        self.set_state(g, AnytypeState::Reconnecting { attempt: 1 });
    }

    /// Server `server`'s state; `None` when it is not the Anytype server.
    pub fn state(&self, server: &str) -> Option<AnytypeState> {
        let g = self.lock();
        g.server
            .as_ref()
            .filter(|s| s.name == server)
            .map(|_| g.state.clone())
    }

    /// The last address an endpoint was installed at (kept after a loss).
    pub fn last_addr(&self) -> Option<SocketAddr> {
        self.lock().last_addr
    }

    /// The state the endpoint is installed into.
    pub(crate) fn mcp(&self) -> &Arc<McpState> {
        &self.mcp
    }

    /// The installed endpoint's address and tier, while `Ready`.
    pub fn installed(&self) -> Option<(SocketAddr, AnytypeTier)> {
        self.lock().installed
    }

    /// Bumped on every change of state or endpoint.
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    /// One connect, single flight: joins the flight of the current generation, waits out an
    /// older one, or starts one. `connecting`: show `Connecting` while it runs. `on_retry`: the
    /// state a failure the backoff retries leaves (`None`: `Failed`). `.1`: this call started it.
    async fn attempt(&self, connecting: bool, on_retry: Option<AnytypeState>) -> (Settled, bool) {
        enum Step {
            Done(Settled),
            Join(watch::Receiver<Option<Settled>>, bool),
            WaitOld(watch::Receiver<Option<Settled>>),
        }
        loop {
            let mut start = None;
            let step = {
                let mut g = self.lock();
                let gen = self.generation.load(Ordering::SeqCst);
                match &g.flight {
                    Some((fg, rx)) if *fg == gen => Step::Join(rx.clone(), false),
                    Some((_, rx)) => Step::WaitOld(rx.clone()),
                    None => match (g.server.clone().filter(|s| s.on), self.me.upgrade()) {
                        (Some(server), Some(me)) => {
                            let (tx, rx) = watch::channel(None);
                            g.flight = Some((gen, rx.clone()));
                            if connecting {
                                self.set_state(&mut g, AnytypeState::Connecting);
                            }
                            // On the attached runtime when there is one (final review M2): a
                            // port check from egress must not run its connect on the egress's
                            // runtime, which a runtime rebuild drops mid-connect.
                            let rt = g.attached.as_ref().map(|a| a.rt.clone());
                            let guard = FlightGuard(me.clone(), rx.clone());
                            let on_retry = on_retry.clone();
                            start = Some((rt, async move {
                                let settled = me.run_connect(gen, server, on_retry).await;
                                // Cleared before the waiters wake, so none sees a finished flight.
                                drop(guard);
                                let _ = tx.send(Some(settled));
                            }));
                            Step::Join(rx, true)
                        }
                        (None, _) => Step::Done(Settled {
                            state: AnytypeState::Idle,
                            retry: None,
                        }),
                        (_, None) => Step::Done(Settled {
                            state: g.state.clone(),
                            retry: None,
                        }),
                    },
                }
            };
            // Spawned with the lock released: a runtime that is shutting down drops the task at
            // once, and its guard (moved in, so a task that never runs still clears its flight)
            // takes the lock.
            if let Some((rt, task)) = start {
                match rt {
                    Some(rt) => drop(rt.spawn(task)),
                    None => drop(tokio::spawn(task)),
                }
            }
            // A connect started from `Ready` dropped the endpoint (`set_state`).
            self.publish();
            match step {
                Step::Done(s) => return (s, false),
                Step::WaitOld(mut rx) => {
                    let _ = rx.wait_for(Option::is_some).await;
                    tokio::task::yield_now().await;
                }
                Step::Join(mut rx, started) => {
                    let settled = match rx.wait_for(Option::is_some).await {
                        Ok(s) => s.clone().expect("settled"),
                        Err(_) => self.stale(),
                    };
                    return (settled, started);
                }
            }
        }
    }

    /// Finds the stored package, connects to it and applies the reply. No lock is held across
    /// a host call.
    async fn run_connect(
        &self,
        gen: u64,
        server: AnytypeServer,
        on_retry: Option<AnytypeState>,
    ) -> Settled {
        let Some(host) = self.host.clone() else {
            return self.settle(
                gen,
                &server,
                Reply::State(AnytypeState::NotInstalled),
                on_retry,
            );
        };
        // Decision 6: the pin is checked again before every bind.
        let found = self.find().await;
        if self.generation.load(Ordering::SeqCst) != gen {
            return self.stale();
        }
        let Some(pin) = found
            .trusted
            .iter()
            .find(|(p, _)| *p == server.package)
            .map(|(_, pin)| pin.clone())
        else {
            let st = if found.untrusted.contains(&server.package) {
                AnytypeState::Untrusted
            } else {
                AnytypeState::NotInstalled
            };
            return self.settle(gen, &server, Reply::State(st), on_retry);
        };
        let pkg = server.package.clone();
        let res =
            tokio::task::spawn_blocking(move || host.connect(&pkg, &pin, CONNECT_TIMEOUT_MS)).await;
        let reply = match res {
            Ok(Ok(r)) => Reply::Host(r),
            Ok(Err(e)) => {
                log::warn!("anytype: connect failed: {e}");
                Reply::Code(code::INTERNAL)
            }
            Err(e) => {
                log::warn!("anytype: connect did not finish: {e}");
                Reply::Code(code::INTERNAL)
            }
        };
        self.settle(gen, &server, reply, on_retry)
    }

    fn stale(&self) -> Settled {
        Settled {
            state: self.lock().state.clone(),
            retry: None,
        }
    }

    /// Applies a connect's reply, if it is still the current generation's and the server is
    /// unchanged. A late reply installs nothing, and its binding is closed unless the current
    /// server still wants that package bound.
    fn settle(
        &self,
        gen: u64,
        server: &AnytypeServer,
        reply: Reply,
        on_retry: Option<AnytypeState>,
    ) -> Settled {
        let mut close = None;
        let settled = {
            let mut g = self.lock();
            // The flight ends with its result, under the same lock: a port check that comes
            // after the result is applied starts a new connect instead of joining this finished
            // one and reusing its answer (Task 5 fix round 1). [`FlightGuard`] still clears it on
            // any other way out. The generation names this flight here: no other flight of it
            // can start until this clear, and its guard drops only after.
            if g.flight.as_ref().is_some_and(|(fg, _)| *fg == gen) {
                g.flight = None;
            }
            let rt = g.attached.as_ref().map(|a| a.rt.clone());
            let current =
                self.generation.load(Ordering::SeqCst) == gen && g.server.as_ref() == Some(server);
            if !current {
                let wanted = g.attached.is_some()
                    && g.server
                        .as_ref()
                        .is_some_and(|s| s.on && s.package == server.package);
                if reply.is_ok() && !wanted {
                    close = Some((server.package.clone(), rt));
                }
                Settled {
                    state: g.state.clone(),
                    retry: None,
                }
            } else {
                let (st, retry) = self.apply(&mut g, server, reply, on_retry);
                // Bound only while the runtime runs (Decision 13); a failure unbinds.
                if g.attached.is_none() || matches!(st, AnytypeState::Failed { .. }) {
                    close = Some((server.package.clone(), rt));
                }
                self.set_state(&mut g, st.clone());
                Settled { state: st, retry }
            }
        };
        self.publish();
        if let Some((pkg, rt)) = close {
            self.close_later(pkg, rt);
        }
        settled
    }

    /// The state a current reply leads to; installs the key and endpoint on a good OK.
    fn apply(
        &self,
        g: &mut Inner,
        server: &AnytypeServer,
        reply: Reply,
        on_retry: Option<AnytypeState>,
    ) -> (AnytypeState, Option<i32>) {
        let reply = match reply {
            Reply::State(st) => return (st, None),
            Reply::Code(c) => AnytypeReply {
                code: c,
                base_url: None,
                api_key: None,
            },
            Reply::Host(r) => r,
        };
        match reply.code {
            code::OK => {
                let addr = reply.base_url.as_deref().and_then(endpoint_addr);
                let key = reply.api_key.filter(|k| !k.is_empty());
                let (Some(addr), Some(key)) = (addr, key) else {
                    log::warn!("anytype: malformed endpoint");
                    return (
                        AnytypeState::Failed {
                            code: code::INTERNAL,
                        },
                        None,
                    );
                };
                let Some(a) = &g.attached else {
                    return (AnytypeState::Idle, None);
                };
                let binding = secret_binding(&server.name, addr);
                let digest: [u8; 32] = Sha256::digest(key.as_bytes()).into();
                // The same address with another key (re-approved): published as a new endpoint.
                let rekeyed = g.installed == Some((addr, server.tier))
                    && g.key_digest.is_some_and(|d| d != digest);
                if let Err(e) = a.secrets.set_ephemeral(binding, key) {
                    log::warn!("anytype: key not installed: {e}");
                    return (
                        AnytypeState::Failed {
                            code: code::INTERNAL,
                        },
                        None,
                    );
                }
                // A port check that finds the same address and key installs nothing new: the
                // ticket and the runtime's entry stay (only a change starts a new session).
                if g.installed != Some((addr, server.tier)) || g.key_digest != Some(digest) {
                    g.installs += 1;
                }
                g.key_name = Some(secret_name(&server.name));
                g.key_digest = Some(digest);
                g.republish |= rekeyed;
                g.installed = Some((addr, server.tier));
                g.last_addr = Some(addr);
                self.changes.send_modify(|n| *n += 1);
                let generation = self.generation.load(Ordering::SeqCst);
                let port = addr.port();
                (AnytypeState::Ready { port, generation }, None)
            }
            code::NOT_LOGGED_IN => (AnytypeState::NotSignedIn, None),
            code::APPROVAL_REQUIRED => (AnytypeState::ApprovalNeeded, None),
            code::NOT_INSTALLED => (AnytypeState::NotInstalled, None),
            code::UNTRUSTED => (AnytypeState::Untrusted, None),
            c => {
                let st = match (&g.attached, on_retry) {
                    (Some(_), Some(st)) => st,
                    _ => AnytypeState::Failed { code: c },
                };
                let retry = matches!(st, AnytypeState::Reconnecting { .. }).then_some(c);
                (st, retry)
            }
        }
    }

    /// One reconnect run, from `cmd`. Returns the command that cut it short, if any.
    async fn run(&self, cmd: Cmd, rx: &mut mpsc::UnboundedReceiver<Cmd>) -> Option<Cmd> {
        let mut tries = match cmd {
            Cmd::Connect => {
                let on_retry = AnytypeState::Reconnecting { attempt: 2 };
                let (s, _) = self.attempt(true, Some(on_retry)).await;
                s.retry?;
                1
            }
            Cmd::Lost => 0,
            Cmd::Backoff { tries } => tries,
        };
        let mut waits = 0;
        while tries < MAX_TRIES {
            let wait = Duration::from_millis(BACKOFF_MS[waits.min(BACKOFF_MS.len() - 1)]);
            waits += 1;
            tokio::select! {
                cmd = rx.recv() => return cmd,
                _ = tokio::time::sleep(wait) => {}
            }
            // Another connect (a Settings action) settled it meanwhile.
            if !matches!(self.lock().state, AnytypeState::Reconnecting { .. }) {
                return None;
            }
            tries += 1;
            let on_retry =
                (tries < MAX_TRIES).then_some(AnytypeState::Reconnecting { attempt: tries + 1 });
            let (s, _) = self.attempt(false, on_retry).await;
            s.retry?;
        }
        None
    }
}

/// The link's task while attached: runs each command's reconnect run; aborted on detach.
async fn run_loop(link: Weak<AnytypeLink>, mut rx: mpsc::UnboundedReceiver<Cmd>) {
    while let Some(mut cmd) = rx.recv().await {
        loop {
            let Some(l) = link.upgrade() else {
                return;
            };
            match l.run(cmd, &mut rx).await {
                Some(next) => cmd = next,
                None => break,
            }
        }
    }
}

/// A connect's reply, or the state a find already decided.
enum Reply {
    State(AnytypeState),
    Code(i32),
    Host(AnytypeReply),
}

impl Reply {
    fn is_ok(&self) -> bool {
        matches!(self, Self::Host(r) if r.code == code::OK)
    }
}

/// Clears the link's flight `.1` when its connect task ends (or panics). Only that flight: once
/// its settle has cleared it, a port check may start a newer flight of the same generation
/// before this drops (final review M1), and that one is left alone.
struct FlightGuard(Arc<AnytypeLink>, watch::Receiver<Option<Settled>>);

impl Drop for FlightGuard {
    fn drop(&mut self) {
        let mut g = self.0.lock();
        if g.flight
            .as_ref()
            .is_some_and(|(_, rx)| rx.same_channel(&self.1))
        {
            g.flight = None;
        }
    }
}
