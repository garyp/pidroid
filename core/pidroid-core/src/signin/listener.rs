//! The loopback callback listener of a sign-in (spec C12, C20).
//!
//! It follows upstream's shared callback server (`OA/callback-server.js` L43–77): the method and
//! exact path, then `state`, then `?error=`, then `code` (and the issued `client_id` for SIWC,
//! `OA/openai-chatgpt.js` L39–41), then the claim, then the exchange, and only then the page.
//! An MCP sign-in checks the RFC 9207 `iss` between `state` and `?error=` (Phase 5 design "The
//! sign-in session" 3, D13).
//! Any local app can reach it, so every request is treated as hostile:
//! - a request that does not prove it belongs to this sign-in (a wrong path, a missing or wrong
//!   `state`) never ends it, `?error=` included;
//! - a code is exchanged at most once: the claim in [`Expect::claimed`] is shared with the paste
//!   fallback (F5);
//! - the listener closes, with every connection it accepted (UPCL L29; `OA/callback-server.js`
//!   L136–144), at every exit: a claimed callback's answer, a provider error, the request cap,
//!   [`Listener::close`] and drop;
//! - at most [`MAX_CONNECTIONS`] connections are open at once;
//! - every request counts toward [`MAX_REQUESTS`], those hyper answers itself (431, 400)
//!   included.

use std::convert::Infallible;
use std::fmt;
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use futures::future::BoxFuture;
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{watch, Notify, OwnedSemaphorePermit, Semaphore};
use tokio::task::{JoinHandle, JoinSet};
use zeroize::Zeroizing;

use super::pages::{error_page, success_page};
use super::pkce::ct_eq;
use super::{MAX_CONNECTIONS, MAX_HEAD, MAX_REQUESTS, READ_TIMEOUT};
use crate::mcp::oauth::rules::{check_iss, IssError};

/// What a callback must carry to belong to this sign-in.
pub struct Expect {
    /// The exact redirect path; for OpenRouter it holds the random suffix, which stands in for
    /// `state`.
    pub path: String,
    /// The expected `state` (SIWC); `None` when the flow sends none (OpenRouter).
    pub state: Option<Zeroizing<String>>,
    /// Whether the callback must carry the issued `client_id` (SIWC).
    pub need_client_id: bool,
    /// The RFC 9207 `iss` rule of an MCP sign-in; `None` for 2h's providers, which never read
    /// `iss`.
    pub iss: Option<IssRule>,
    /// The one claim on this sign-in's code, shared by the listener and the paste path (F5).
    pub claimed: Arc<AtomicBool>,
}

impl Expect {
    /// Takes the claim: `true` exactly once per sign-in.
    pub(crate) fn try_claim(&self) -> bool {
        self.claimed
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    /// Test-only: [`Self::try_claim`].
    #[cfg(feature = "test-hooks")]
    pub fn try_claim_for_test(&self) -> bool {
        self.try_claim()
    }
}

impl fmt::Debug for Expect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Expect")
            .field("path", &"<redacted>")
            .field("state", &self.state.as_ref().map(|_| "<redacted>"))
            .field("need_client_id", &self.need_client_id)
            .field("iss", &self.iss)
            .field("claimed", &self.claimed.load(Ordering::SeqCst))
            .finish()
    }
}

/// The authorization server a callback's `iss` must name (design "The `iss` check").
#[derive(Debug, Clone)]
pub struct IssRule {
    /// The expected issuer, exactly as discovery recorded it.
    pub expected: String,
    /// Whether the authorization server advertises
    /// `authorization_response_iss_parameter_supported`.
    pub advertised: bool,
}

/// A callback that passed every check.
pub struct Callback {
    pub code: Zeroizing<String>,
    /// The issued client id (SIWC), when [`Expect::need_client_id`].
    pub client_id: Option<String>,
}

impl fmt::Debug for Callback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Callback")
            .field("code", &"<redacted>")
            .field("client_id", &self.client_id)
            .finish()
    }
}

/// How the listener's part of a sign-in ended.
#[derive(Debug)]
pub enum Outcome {
    /// A matching callback; the session exchanges its code.
    Claimed(Callback),
    /// The provider's `error` value when it matches `[a-z_]{1,64}`, else `"error"`.
    ProviderError(String),
    /// The callback carried this sign-in's `state` but failed the `iss` check: the answer came
    /// from another sign-in service (D13). Its `error`, if any, was not read.
    OtherService(IssError),
    /// More than [`MAX_REQUESTS`] requests reached the listener (F10). This is a local cap, never
    /// worded as the provider's answer.
    TooManyRequests,
}

/// Why a callback did not pass [`check_callback`].
#[derive(Debug)]
pub enum Reject {
    /// It does not belong to this sign-in, or lacks a value; the sign-in keeps waiting (400).
    KeepWaiting,
    /// It ends the sign-in (a matching `error=`).
    Ended(Outcome),
    /// It carries this sign-in's `state` but fails the `iss` check: it ends the sign-in as
    /// [`Outcome::OtherService`] (D13).
    Iss(IssError),
}

impl Reject {
    /// How the sign-in ends; `None` when it keeps waiting.
    pub(crate) fn ending(self) -> Option<Outcome> {
        match self {
            Self::KeepWaiting => None,
            Self::Ended(outcome) => Some(outcome),
            Self::Iss(e) => Some(Outcome::OtherService(e)),
        }
    }
}

/// Checks a callback's raw query string, in upstream's order: `state`, then `iss` when
/// [`Expect::iss`] is set, then `error`, then `code` and `client_id`. It does not claim. The
/// listener and the paste path both use it (F5).
///
/// A parameter given twice counts as missing; a repeated `iss` is a mismatch. A failed `iss`
/// check ends the sign-in without reading `error`, `error_description` or `error_uri`.
pub(crate) fn check_callback(expect: &Expect, query: &str) -> Result<Callback, Reject> {
    let mut states: Vec<Zeroizing<String>> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    let mut codes: Vec<Zeroizing<String>> = Vec::new();
    let mut client_ids: Vec<String> = Vec::new();
    let mut isses: Vec<String> = Vec::new();
    for (k, v) in form_urlencoded::parse(query.as_bytes()) {
        match &*k {
            "state" => states.push(Zeroizing::new(v.into_owned())),
            "error" => errors.push(v.into_owned()),
            "code" => codes.push(Zeroizing::new(v.into_owned())),
            "client_id" => client_ids.push(v.into_owned()),
            "iss" => isses.push(v.into_owned()),
            _ => {}
        }
    }
    if let Some(want) = &expect.state {
        let ok = match states.as_slice() {
            [got] => !want.is_empty() && ct_eq(got.as_bytes(), want.as_bytes()),
            _ => false,
        };
        if !ok {
            return Err(Reject::KeepWaiting);
        }
    }
    if let Some(rule) = &expect.iss {
        let isses: Vec<&str> = isses.iter().map(String::as_str).collect();
        check_iss(&rule.expected, rule.advertised, &isses).map_err(Reject::Iss)?;
    }
    if !errors.is_empty() {
        let shown = match errors.as_slice() {
            [e] if shown_error(e) => e.clone(),
            _ => "error".to_string(),
        };
        return Err(Reject::Ended(Outcome::ProviderError(shown)));
    }
    let code = match codes.pop() {
        Some(c) if codes.is_empty() && !c.is_empty() => c,
        _ => return Err(Reject::KeepWaiting),
    };
    let client_id = if expect.need_client_id {
        match client_ids.as_slice() {
            [id] if !id.is_empty() => Some(id.clone()),
            _ => return Err(Reject::KeepWaiting),
        }
    } else {
        None
    };
    Ok(Callback { code, client_id })
}

/// Test-only: [`check_callback`].
#[cfg(feature = "test-hooks")]
pub fn check_callback_for_test(expect: &Expect, query: &str) -> Result<Callback, Reject> {
    check_callback(expect, query)
}

/// An error value is shown only when it matches `[a-z_]{1,64}`.
fn shown_error(e: &str) -> bool {
    (1..=64).contains(&e.len()) && e.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
}

/// The session's completion (F5). The listener calls it at most once per sign-in, after taking
/// the claim, and answers the browser only once it returns: `true` gives 200 and the success
/// page, `false` 502 and the error page. A `ProviderError` or `OtherService` always gets 400 and
/// the error page.
/// The completion runs on a task of its own: neither a client that disconnects nor
/// [`Listener::close`] cancels it, so an exchange already sent always finishes.
pub type Complete = Arc<dyn Fn(Outcome) -> BoxFuture<'static, bool> + Send + Sync>;

struct Shared {
    expect: Expect,
    provider: String,
    complete: Complete,
    requests: AtomicU32,
    /// One permit per open connection ([`MAX_CONNECTIONS`]).
    conns: Arc<Semaphore>,
    /// Asks the accept task to close everything.
    end: Notify,
    ended: watch::Sender<bool>,
}

/// A running loopback listener, bound to `127.0.0.1` only.
/// The ports of the sign-in listeners open in this process. Egress refuses every hop that would
/// reach one ([`crate::egress::SIGN_IN_UNREACHABLE`]): only the user's browser may, and each
/// request it receives counts toward [`MAX_REQUESTS`], which ends the sign-in.
static OPEN_PORTS: Mutex<Vec<u16>> = Mutex::new(Vec::new());

/// The ports of the sign-in listeners open now.
pub fn open_ports() -> Vec<u16> {
    OPEN_PORTS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// A port in [`OPEN_PORTS`] while this lives.
struct OpenPort(u16);

impl OpenPort {
    fn register(port: u16) -> Self {
        OPEN_PORTS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(port);
        Self(port)
    }
}

impl Drop for OpenPort {
    fn drop(&mut self) {
        let mut open = OPEN_PORTS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = open.iter().position(|p| *p == self.0) {
            open.swap_remove(i);
        }
    }
}

pub struct Listener {
    port: u16,
    shared: Arc<Shared>,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl Listener {
    /// Binds `127.0.0.1:<port>` (`0`: any free port) and starts serving.
    pub async fn bind(
        port: u16,
        expect: Expect,
        provider: String,
        complete: Complete,
    ) -> std::io::Result<Listener> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
        let port = listener.local_addr()?.port();
        let (ended, _) = watch::channel(false);
        let shared = Arc::new(Shared {
            expect,
            provider,
            complete,
            requests: AtomicU32::new(0),
            conns: Arc::new(Semaphore::new(MAX_CONNECTIONS)),
            end: Notify::new(),
            ended,
        });
        // Open until the accept task drops the socket.
        let open = OpenPort::register(port);
        let shared_for_task = shared.clone();
        let task = tokio::spawn(async move {
            let _open = open;
            accept(listener, shared_for_task).await
        });
        Ok(Listener {
            port,
            shared,
            task: Mutex::new(Some(task)),
        })
    }

    /// The bound port.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Becomes `true` once the listener has closed.
    pub fn ended(&self) -> watch::Receiver<bool> {
        self.shared.ended.subscribe()
    }

    /// Stops accepting and closes every connection (their tasks are aborted). When it returns,
    /// the port is free and every accepted socket is closed. A completion still running is not
    /// cancelled.
    pub async fn close(&self) {
        self.shared.end.notify_one();
        let task = self.task.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(task) = task {
            // The accept task drops the listener and shuts its connections down, then returns.
            let _ = task.await;
        }
        self.shared.ended.send_replace(true);
    }
}

impl Drop for Listener {
    /// Asks the accept task to close everything; it does so at once, without waiting for this
    /// drop. Use [`Self::close`] to wait until the port is free.
    fn drop(&mut self) {
        self.shared.end.notify_one();
    }
}

impl fmt::Debug for Listener {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Listener")
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

async fn accept(listener: TcpListener, shared: Arc<Shared>) {
    let mut conns = JoinSet::new();
    loop {
        tokio::select! {
            _ = shared.end.notified() => break,
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => {
                    while conns.try_join_next().is_some() {}
                    // At most MAX_CONNECTIONS open at once; past that a new socket is closed at
                    // once, so no local app can use up the process's descriptors.
                    let Ok(permit) = shared.conns.clone().try_acquire_owned() else {
                        drop(stream);
                        continue;
                    };
                    conns.spawn(connection(stream, shared.clone(), permit));
                }
                // Out of descriptors and the like: do not spin.
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            },
        }
    }
    drop(listener);
    // Aborts every connection, idle preconnects included, and waits until they are gone.
    conns.shutdown().await;
    shared.ended.send_replace(true);
}

/// Ends the listener when a connection that took the sign-in's outcome finishes: after its answer
/// is written, or if it panics.
struct EndOnDrop {
    shared: Arc<Shared>,
    terminal: Arc<AtomicBool>,
}

impl Drop for EndOnDrop {
    fn drop(&mut self) {
        if self.terminal.load(Ordering::SeqCst) {
            self.shared.end.notify_one();
        }
    }
}

async fn connection(stream: TcpStream, shared: Arc<Shared>, _permit: OwnedSemaphorePermit) {
    let _ = stream.set_nodelay(true);
    let terminal = Arc::new(AtomicBool::new(false));
    let _end = EndOnDrop {
        shared: shared.clone(),
        terminal: terminal.clone(),
    };
    let svc = {
        let (shared, terminal) = (shared.clone(), terminal.clone());
        service_fn(move |req| handle(shared.clone(), terminal.clone(), req))
    };
    let served = http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(READ_TIMEOUT)
        .max_buf_size(MAX_HEAD)
        .keep_alive(false)
        .serve_connection(TokioIo::new(stream), svc)
        .await;
    // A request hyper answered itself (431 for a head over MAX_HEAD, 400 for one it cannot
    // parse) never reached `handle`; it counts toward the cap all the same (Phase 4b Task 3), so
    // no flood of them is unbounded. The 33rd such request ends the sign-in as `handle` would.
    if served.is_err_and(|e| e.is_parse() || e.is_parse_too_large())
        && count_request(&shared) > MAX_REQUESTS
        && shared.expect.try_claim()
    {
        terminal.store(true, Ordering::SeqCst);
        run_complete(&shared, Outcome::TooManyRequests).await;
    }
}

/// Counts one request toward [`MAX_REQUESTS`]; its number, from 1.
fn count_request(shared: &Shared) -> u32 {
    shared
        .requests
        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
            Some(n.saturating_add(1))
        })
        .unwrap_or(u32::MAX)
        .saturating_add(1)
}

async fn handle(
    shared: Arc<Shared>,
    terminal: Arc<AtomicBool>,
    req: Request<Incoming>,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let n = count_request(&shared);
    if n > MAX_REQUESTS {
        // Request 33 ends the sign-in, unless a callback was claimed already: a code that has
        // been sent always finishes.
        if shared.expect.try_claim() {
            terminal.store(true, Ordering::SeqCst);
            run_complete(&shared, Outcome::TooManyRequests).await;
        }
        return Ok(answer(StatusCode::TOO_MANY_REQUESTS, error_page()));
    }
    let path_ok = ct_eq(req.uri().path().as_bytes(), shared.expect.path.as_bytes());
    if req.method() != Method::GET || !path_ok {
        return Ok(answer(StatusCode::NOT_FOUND, error_page()));
    }
    let query = req.uri().query().unwrap_or("");
    Ok(
        match check_callback(&shared.expect, query).map_err(Reject::ending) {
            Err(None) => answer(StatusCode::BAD_REQUEST, error_page()),
            Err(Some(outcome)) => {
                if !shared.expect.try_claim() {
                    return Ok(answer(StatusCode::CONFLICT, error_page()));
                }
                terminal.store(true, Ordering::SeqCst);
                run_complete(&shared, outcome).await;
                answer(StatusCode::BAD_REQUEST, error_page())
            }
            Ok(callback) => {
                if !shared.expect.try_claim() {
                    return Ok(answer(StatusCode::CONFLICT, error_page()));
                }
                terminal.store(true, Ordering::SeqCst);
                if run_complete(&shared, Outcome::Claimed(callback)).await {
                    answer(StatusCode::OK, success_page(&shared.provider))
                } else {
                    answer(StatusCode::BAD_GATEWAY, error_page())
                }
            }
        },
    )
}

/// Runs the completion on its own task. Hyper drops a handler whose client went away, and
/// [`Listener::close`] aborts the connections; neither may abandon an exchange already sent.
/// A completion that panics counts as `false`.
async fn run_complete(shared: &Shared, outcome: Outcome) -> bool {
    tokio::spawn((shared.complete)(outcome))
        .await
        .unwrap_or(false)
}

fn answer(status: StatusCode, page: String) -> Response<Full<Bytes>> {
    let mut r = Response::new(Full::new(Bytes::from(page)));
    *r.status_mut() = status;
    let h = r.headers_mut();
    for (k, v) in [
        ("content-type", "text/html; charset=utf-8"),
        ("cache-control", "no-store"),
        ("connection", "close"),
        ("content-security-policy", "default-src 'none'"),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "no-referrer"),
    ] {
        h.insert(k, hyper::header::HeaderValue::from_static(v));
    }
    r
}
