//! The debug mock model server (spec C25), shared by the Rust tests and the debug APK (the core's
//! `test-hooks` JNI starts it on `127.0.0.1:`[`MOCK_PORT`]; plan 2g Task 12B ported it from the
//! Kotlin `MockServer.kt` / `MockApi.kt` as of Task 11, commit e8456f7).
//!
//! It stands in for every shipped provider API ([`api`]: Anthropic, OpenAI completions and
//! responses, Google, Mistral; the debug core rewrites every built-in origin and `http://llm.test`
//! to it): every model request gets an answer in its own API's stream, as a chunked
//! `text/event-stream`, one SSE event per chunk, with no sleeps. A plain answer is the
//! `anthropic_hello.sse` fixture's text plus ` (auth <ok|none|wrong>)`: whether the request's own
//! API's key header held `test-key` ([`auth`]). `GET /v1/models` answers [`MODELS`]. Connections
//! are kept alive (the Rust client pools them). Every journey marker below is read from the
//! request's last user text, whatever its API.
//!
//! Scripted turns ([`SCRIPTS`], marker to fixture): a request whose last message is a user message
//! containing a marker, with no `tool_result`, gets that marker's script instead: the tool write
//! ([`TOOL_WRITE_MARKER`], `anthropic_tool_write.sse`: the model asks to write `/files/notes.md`),
//! `render_ui` ([`RENDER_UI_MARKER`], `anthropic_render_ui.sse`) or `grep` ([`GREP_MARKER`],
//! `anthropic_tool_grep.sse`). The request after the tool ran ends with its `tool_result` and gets
//! the plain answer again. Only the last message counts, so a later turn of a conversation whose
//! history holds an earlier marker and `tool_result` can be scripted too. Each scripted reply gets
//! its own call id (`toolu_s<n>`).
//!
//! Stall mode ([`MockProvider::arm_stall`]): the first request whose body contains
//! [`STALL_MARKER`] stops for [`STALL_MS`] after its first text delta, so the runtime can be
//! poisoned mid-stream.
//!
//! Journey markers (the user journeys, `docs/testing/user-journeys.md`), read from the text of the
//! request's last message (before any effort markers) when it is a user message:
//! - `pidroid-call:<tool> <json>` ([`CALL_MARKER`]): the model calls `<tool>` with the JSON object
//!   that ends the line (sent as written). The request after it ran ends with that call's
//!   `tool_result`, and the model answers `Tool result: <its text>` (`Tool error: ...` for an error
//!   result), so a test sees what the tool returned, whitespace folded and Markdown marks dropped
//!   ([`echo`]).
//! - `pidroid-probe:<needle>` ([`PROBE_MARKER`]): the answer is `Probe found` when the request
//!   holds `<needle>` (the rest of the line) outside its last message (in the system prompt, or an
//!   earlier message), else `Probe missing`. The request is searched as JSON text
//!   ([`api::before_last`]; `/` is written as is, so a needle may hold a path, journey J31).
//! - `pidroid-probe-user:<needle>` ([`PROBE_USER_MARKER`]; the needle ends at the first
//!   whitespace): the same answer when the last message holds `<needle>` outside the marker and its
//!   needle (everything the turn added to what the user typed, such as an invoked skill's block,
//!   journey J28, or a prompt template's text, J34).
//! - `pidroid-attach-echo` ([`ATTACH_ECHO_MARKER`]): the answer lists the message's images (type
//!   and size from their bytes) and the `/inbox/attachments/` paths its text names.
//! - `pidroid-fail-runs:<token>` ([`FAIL_MARKER`]): the first [`FAIL_ATTEMPTS`] requests with that
//!   token are answered 500 (one run's first attempt and Durable's 3 retries), later ones normally.
//! - `pidroid-mcp-count` ([`MCP_COUNT_MARKER`]): the answer is `MCP calls: <n>`, the `tools/call`
//!   requests `/mcp` has answered so far.
//!
//! A surface's action turn is `<ui_action>{json}</ui_action>`: the A2UI action message as JSON, its
//! `<` escaped and the quotes of its strings escaped too, so a marker inside it would not read as
//! one. For such a turn the journey markers are read from the frame's `action.userMessage` instead
//! ([`marker_text`]): a surface's button whose event carries
//! `userMessage = "pidroid-call:<tool> <json>"` makes the mock call `<tool>` when tapped.
//!
//! Paths under `/page/` serve the test web pages ([`PAGES`]) and redirects ([`redirect`]); the debug
//! core rewrites the origins `http://page.test`, `http://example.com` and `http://www.example.com`
//! to this server, so `web_fetch` reaches them through Rust's egress.
//!
//! `/mcp` is an MCP server over Streamable HTTP for the MCP journeys (J32–J33) ([`mcp`]);
//! `/mcp-down` answers 503 to everything. The debug core rewrites `http://mcp.test` to this server.
//!
//! `/mcp-oauth` and `/mcp-oauth-2` serve `/mcp`'s answers behind OAuth, and the `/.well-known/`
//! paths and `/oauth/` routes are their authorization server ([`mcp_oauth`], Phase 5; configured
//! with [`MockProvider::configure_mcp_oauth`], scripted with [`MockProvider::arm_mcp_oauth`]). The
//! debug core rewrites `https://mcp.test` and `https://as.test` to this server.
//!
//! The OAuth routes (`/api/accounts/authorize`, `/api/accounts/oauth/token`, `/auth`,
//! `/api/v1/auth/keys`) are a mock ChatGPT and OpenRouter sign-in server ([`oauth`], plan 2h
//! Task 3; scripted with [`MockProvider::arm_oauth`]). A model request with `Authorization: Bearer
//! <a live mock-access-* or mock-or-key-*>` gets `(auth ok)`. The debug core rewrites
//! `https://auth.openai.com` and `https://openrouter.ai` to this server.
//!
//! The server runs on its own thread with its own tokio runtime, so it never depends on (or
//! blocks) the core's runtime.
mod api;
mod mcp;
mod mcp_oauth;
mod oauth;

pub use api::{
    api_of, auth, before_last, has_text_delta, images, last_tool_result, last_user_text, perf_sse,
    text_sse, tool_call_sse, Api, Auth, PerfEvent, ToolResult, KEY,
};
pub use mcp::MCP_TOKEN;
pub use mcp_oauth::{
    Iss, McpOAuthArm, McpOAuthConfig, McpOAuthCounts, Meta, Prm, MCP_PRESET_CLIENT_ID, RESOURCES,
};
pub use oauth::{OAuthArm, MOCK_ISSUED_CLIENT_ID, MOCK_TEST_CLIENT_ID};

use crate::ChanBody;
use base64::Engine as _;
use bytes::Bytes;
use http_body_util::{BodyExt, Either, Full};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use regex::Regex;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, Notify};
use tokio::task::JoinSet;

/// A fixed port, so the debug APK's origin is the same in every process.
pub const MOCK_PORT: u16 = 18080;
/// Text a test sends to make its request stall (see [`MockProvider::arm_stall`]).
pub const STALL_MARKER: &str = "pidroid-stall-once";
/// How long an armed stall holds the stream.
pub const STALL_MS: u64 = 10_000;
/// Text a test sends to get the scripted tool write.
pub const TOOL_WRITE_MARKER: &str = "pidroid-tool-write";
/// Text a test sends to get the scripted `render_ui` call.
pub const RENDER_UI_MARKER: &str = "pidroid-render-ui";
/// Text a test sends to get the scripted `grep` call.
pub const GREP_MARKER: &str = "pidroid-grep";
/// `pidroid-call:<tool> <json>`: the scripted call of any tool.
pub const CALL_MARKER: &str = "pidroid-call:";
/// `pidroid-probe:<needle>`: whether the request holds `<needle>` before its last message.
pub const PROBE_MARKER: &str = "pidroid-probe:";
/// `pidroid-probe-user:<needle>`: whether the last message holds `<needle>` outside the marker.
pub const PROBE_USER_MARKER: &str = "pidroid-probe-user:";
/// The answer describes the message's attachments.
pub const ATTACH_ECHO_MARKER: &str = "pidroid-attach-echo";
/// `pidroid-fail-runs:<token>`: one failing run.
pub const FAIL_MARKER: &str = "pidroid-fail-runs:";
/// Requests a failing run makes: the first attempt and Durable's 3 retries.
pub const FAIL_ATTEMPTS: u32 = 4;
/// The answer counts the MCP tool calls.
pub const MCP_COUNT_MARKER: &str = "pidroid-mcp-count";
/// Call ids of [`CALL_MARKER`] replies start with this.
const CALL_ID: &str = "toolu_c";
/// `pidroid-perf:<first>:<closing>:<gapMs>:<tag>` (Phase 4 Task 11, the split's measurement): a
/// reply of `<first>` text chunks, one SSE event each, `<gapMs>` apart, chunk `i` carrying
/// `[<tag>.<i>] ` (`<tag>`: letters, digits and `-`, one per turn).
/// With `<closing>` > 0 the reply then calls three tools (a `/workspace` write, `render_ui` and
/// `tool_search`), and the request with their results gets `<closing>` more chunks, numbered
/// on. The mock records each request's serve time and when it wrote each chunk
/// ([`MockProvider::perf_take`]).
pub const PERF_MARKER: &str = "pidroid-perf:";
/// Call ids of [`PERF_MARKER`] replies start with this.
const PERF_ID: &str = "toolu_p";

/// The plain answer's fixture and the scripted turns' (the same files the core's tests use).
const HELLO_SSE: &str = include_str!("../../pidroid-core/tests/fixtures/anthropic_hello.sse");
const SCRIPTS: [(&str, &str); 3] = [
    (
        TOOL_WRITE_MARKER,
        include_str!("../../pidroid-core/tests/fixtures/anthropic_tool_write.sse"),
    ),
    (
        RENDER_UI_MARKER,
        include_str!("../../pidroid-core/tests/fixtures/anthropic_render_ui.sse"),
    ),
    (
        GREP_MARKER,
        include_str!("../../pidroid-core/tests/fixtures/anthropic_tool_grep.sse"),
    ),
];

/// The web pages under `/page/` (served as `text/html`).
pub const PAGES: [(&str, &str); 1] = [(
    "article.html",
    r#"<!doctype html>
<html><head><title>Journey test page</title>
<script>var hidden = "script-text-must-not-show";</script>
<style>body { color: red }</style></head>
<body><h1>Field notes</h1>
<p>The heron waits by the river at dawn.</p>
<ul><li>first item</li><li>second item</li></ul>
<p><a href="https://example.org/more">More notes</a></p>
</body></html>
"#,
)];

/// A redirect under `/page/` (served as `302 Found` with that `Location`): `moved.html` within the
/// site, `lan.html` to this server by its loopback address (another origin than
/// `http://page.test`, on the local network: the in-chat local-network card), `sub.html` (fetched
/// as `http://example.com/page/sub.html`) to a subdomain of its site, which a "site and
/// subdomains" grant covers (`example.com` is in the Public Suffix List's reach; `.test` is not).
pub fn redirect(name: &str, port: u16) -> Option<String> {
    match name {
        "moved.html" => Some("/page/article.html".into()),
        "lan.html" => Some(format!("http://127.0.0.1:{port}/page/article.html")),
        "sub.html" => Some("http://www.example.com/page/article.html".into()),
        _ => None,
    }
}

/// `GET /v1/models`'s answer: two usable ids and one the app refuses (a space).
pub const MODELS: &str = r#"{"data":[{"id":"lan-a"},{"id":"lan-b"},{"id":"bad id"}]}"#;

/// Java's `\s` (ASCII whitespace), which the Kotlin mock's patterns used.
const WS: &str = r" \t\n\x0B\x0C\r";
static CALL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"{}([a-z_]+) (\{{[^\n]*\}})",
        regex::escape(CALL_MARKER)
    ))
    .unwrap()
});
static PROBE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"{}([^\n]+)", regex::escape(PROBE_MARKER))).unwrap());
static PROBE_USER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"{}([^{WS}]+)", regex::escape(PROBE_USER_MARKER))).unwrap()
});
static PERF_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"{}(\d+):(\d+):(\d+):([A-Za-z0-9-]+)",
        regex::escape(PERF_MARKER)
    ))
    .unwrap()
});
static FAIL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"{}([^{WS}]+)", regex::escape(FAIL_MARKER))).unwrap());
static PATH_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"/inbox/attachments/[^{WS}]+")).unwrap());
static MARKS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[`*_#\[\]<>|\\~]").unwrap());
static SPACES_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("[{WS}]+")).unwrap());

/// What the server keeps between requests.
pub(crate) struct State {
    port: u16,
    /// The text of the plain answer (the `anthropic_hello.sse` fixture's text).
    hello: String,
    /// Numbers each scripted reply's tool call id.
    calls: AtomicU64,
    /// Failed requests so far per [`FAIL_MARKER`] token.
    failures: Mutex<HashMap<String, u32>>,
    /// `tools/call` requests `/mcp` has answered ([`MCP_COUNT_MARKER`]).
    pub(crate) mcp_calls: AtomicU64,
    /// `Mcp-Session-Id`s `/mcp` has issued (`j-<n>`), each live until a DELETE ends it.
    pub(crate) mcp_sessions: Mutex<HashSet<String>>,
    pub(crate) mcp_sessions_issued: AtomicU64,
    /// Model requests served so far, of every API.
    served: AtomicU64,
    stall_armed: AtomicBool,
    stall_ms: AtomicU64,
    /// Ends the stalls in progress early ([`MockProvider::release_stall`]).
    stall_release: Arc<Notify>,
    /// The next model request is answered 401 ([`MockProvider::arm_model_401`]).
    unauthorized_armed: AtomicBool,
    oauth: oauth::OAuthState,
    /// The MCP authorization server and its protected resources ([`mcp_oauth`]).
    mcp_oauth: mcp_oauth::McpOAuthState,
    /// What the [`PERF_MARKER`] replies did since the last [`MockProvider::perf_take`].
    perf: Arc<Mutex<PerfLog>>,
}

/// What the [`PERF_MARKER`] replies did ([`MockProvider::perf_take`]).
#[derive(Debug, Default, Clone)]
pub struct PerfLog {
    /// Each perf request's serve time: from its arrival to its last event written.
    pub serve: Vec<Duration>,
    /// When the mock wrote chunk `i` to its connection (its event handed to the HTTP body), by
    /// chunk index.
    pub sent: Vec<Option<std::time::Instant>>,
}

/// The mock, serving until dropped (the debug APK keeps it for the process's life).
pub struct MockProvider {
    addr: SocketAddr,
    state: Arc<State>,
    _stop: oneshot::Sender<()>,
}

impl MockProvider {
    /// Binds `127.0.0.1:<port>` (0: any free port) and serves on a thread of its own with its own
    /// tokio runtime. Fails when the port cannot be bound (taken).
    pub fn start(port: u16) -> std::io::Result<MockProvider> {
        let listener = std::net::TcpListener::bind(("127.0.0.1", port))?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let state = Arc::new(State {
            port: addr.port(),
            hello: fixture_call(HELLO_SSE).0,
            calls: AtomicU64::new(0),
            failures: Mutex::new(HashMap::new()),
            mcp_calls: AtomicU64::new(0),
            mcp_sessions: Mutex::new(HashSet::new()),
            mcp_sessions_issued: AtomicU64::new(0),
            served: AtomicU64::new(0),
            stall_armed: AtomicBool::new(false),
            stall_ms: AtomicU64::new(STALL_MS),
            stall_release: Arc::new(Notify::new()),
            unauthorized_armed: AtomicBool::new(false),
            oauth: oauth::OAuthState::default(),
            mcp_oauth: mcp_oauth::McpOAuthState::default(),
            perf: Arc::new(Mutex::new(PerfLog::default())),
        });
        let (stop, stopped) = oneshot::channel::<()>();
        let sh = state.clone();
        std::thread::Builder::new()
            .name("mock-provider".into())
            .spawn(move || rt.block_on(accept(listener, sh, stopped)))?;
        Ok(MockProvider {
            addr,
            state,
            _stop: stop,
        })
    }

    /// `http://127.0.0.1:<port>`.
    pub fn origin(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Model requests served so far, of every API (a failed one of `pidroid-fail-runs` included).
    pub fn served(&self) -> u64 {
        self.state.served.load(Ordering::SeqCst)
    }

    /// Scripts the OAuth routes ([`OAuthArm`]): each arm applies to the next matching request once
    /// (`ExpiresIn` holds until re-armed).
    pub fn arm_oauth(&self, arm: OAuthArm) {
        self.state.oauth.arm(arm);
    }

    /// Token requests of an authorization code (ChatGPT) or an OpenRouter code so far, answered
    /// or not.
    pub fn oauth_exchanges(&self) -> u64 {
        self.state.oauth.exchanges()
    }

    /// `refresh_token` grants so far, answered or not.
    pub fn oauth_refreshes(&self) -> u64 {
        self.state.oauth.refreshes()
    }

    /// The live access tokens and OpenRouter keys model requests carried, in order.
    pub fn oauth_bearers(&self) -> Vec<String> {
        self.state.oauth.bearers()
    }

    /// Configures the MCP authorization server and its protected resources ([`McpOAuthConfig`]);
    /// registered clients, codes and tokens stay.
    pub fn configure_mcp_oauth(&self, cfg: McpOAuthConfig) {
        self.state.mcp_oauth.configure(cfg);
    }

    /// Scripts the MCP authorization server ([`McpOAuthArm`]).
    pub fn arm_mcp_oauth(&self, arm: McpOAuthArm) {
        self.state.mcp_oauth.arm(arm);
    }

    /// What the MCP authorization server saw so far ([`McpOAuthCounts`]).
    pub fn mcp_oauth_counts(&self) -> McpOAuthCounts {
        self.state.mcp_oauth.counts()
    }

    /// The next model request, of any API, is answered `401` with an OpenAI-style
    /// `invalid_api_key` error (once).
    pub fn arm_model_401(&self) {
        self.state.unauthorized_armed.store(true, Ordering::SeqCst);
    }

    /// Every access token, refresh token and OpenRouter key issued (for the no-exposure tests).
    pub fn issued_tokens(&self) -> Vec<String> {
        self.state.oauth.issued()
    }

    /// The next request whose body contains [`STALL_MARKER`] stalls for [`STALL_MS`] after its
    /// first text delta (once).
    pub fn arm_stall(&self) {
        self.arm_stall_for(Duration::from_millis(STALL_MS));
    }

    /// [`arm_stall`](Self::arm_stall) with another pause (tests).
    pub fn arm_stall_for(&self, pause: Duration) {
        self.state
            .stall_ms
            .store(pause.as_millis() as u64, Ordering::SeqCst);
        self.state.stall_armed.store(true, Ordering::SeqCst);
    }

    /// What the [`PERF_MARKER`] replies did since the last call (then cleared).
    pub fn perf_take(&self) -> PerfLog {
        std::mem::take(&mut *self.state.perf.lock().unwrap())
    }

    /// Ends every stall in progress now (the reply then goes on as usual) and disarms the next.
    pub fn release_stall(&self) {
        self.state.stall_armed.store(false, Ordering::SeqCst);
        self.state.stall_release.notify_waiters();
    }
}

/// Accepts until `stopped` (the [`MockProvider`] dropped); dropping the `JoinSet` then ends open
/// connections.
async fn accept(
    listener: std::net::TcpListener,
    state: Arc<State>,
    mut stopped: oneshot::Receiver<()>,
) {
    let listener = match tokio::net::TcpListener::from_std(listener) {
        Ok(l) => l,
        Err(e) => {
            log::error!("mock: cannot serve: {e}");
            return;
        }
    };
    let mut conns = JoinSet::new();
    loop {
        tokio::select! {
            _ = &mut stopped => return,
            accepted = listener.accept() => {
                let Ok((stream, _)) = accepted else { continue };
                let _ = stream.set_nodelay(true);
                let sh = state.clone();
                conns.spawn(async move {
                    let svc = service_fn(move |req| handle(sh.clone(), req));
                    if let Err(e) = http1::Builder::new().serve_connection(TokioIo::new(stream), svc).await {
                        // The client went away (e.g. the stalled request aborted by a runtime restart).
                        log::info!("mock: connection ended: {e}");
                    }
                });
                while conns.try_join_next().is_some() {}
            }
        }
    }
}

pub(crate) type Resp = Response<Either<Full<Bytes>, ChanBody>>;

/// A whole reply (`Content-Length`), with its content type and extra headers.
pub(crate) fn reply(
    status: u16,
    content_type: Option<&str>,
    extra: &[(&'static str, String)],
    body: String,
) -> Resp {
    let mut r = Response::new(Either::Left(Full::new(Bytes::from(body))));
    *r.status_mut() = StatusCode::from_u16(status).expect("valid status");
    let h = r.headers_mut();
    if let Some(t) = content_type {
        h.insert("content-type", t.parse().expect("valid content type"));
    }
    for (k, v) in extra {
        h.insert(*k, v.parse().expect("valid header value"));
    }
    r
}

async fn handle(state: Arc<State>, req: Request<Incoming>) -> Result<Resp, Infallible> {
    let (parts, body) = req.into_parts();
    let body = body
        .collect()
        .await
        .map(|c| c.to_bytes())
        .unwrap_or_default();
    let body = String::from_utf8_lossy(&body).into_owned();
    let method = parts.method.as_str();
    let path = parts.uri.path();
    let query = parts.uri.query().unwrap_or("");
    // Lowercase names (hyper's); a repeated header keeps its last value.
    let headers: HashMap<String, String> = parts
        .headers
        .iter()
        .map(|(k, v)| {
            (
                k.as_str().to_string(),
                String::from_utf8_lossy(v.as_bytes()).trim().to_string(),
            )
        })
        .collect();
    if let Some(name) = path.strip_prefix("/page/") {
        return Ok(page(&state, name));
    }
    if path == "/mcp" || path == "/mcp-down" {
        return Ok(mcp::serve(&state, method, path, &headers, &body));
    }
    if let Some(r) = mcp_oauth::serve(&state, method, path, query, &headers, &body).await {
        return Ok(r);
    }
    if let Some(r) = oauth::serve(&state.oauth, method, path, query, &body).await {
        return Ok(r);
    }
    if method == "GET" && path == "/v1/models" {
        return Ok(reply(200, Some("application/json"), &[], MODELS.into()));
    }
    let Some(api) = api_of(method, path) else {
        log::info!("mock: 404 for {method} {}", parts.uri);
        return Ok(reply(404, None, &[], String::new()));
    };
    Ok(model(&state, api, path, &headers, &body))
}

/// A test web page ([`PAGES`]), a redirect ([`redirect`]), or 404.
fn page(state: &State, name: &str) -> Resp {
    if let Some(target) = redirect(name, state.port) {
        return reply(302, None, &[("location", target)], String::new());
    }
    match PAGES.iter().find(|(n, _)| *n == name) {
        Some((_, html)) => reply(200, Some("text/html; charset=utf-8"), &[], html.to_string()),
        None => reply(404, None, &[], String::new()),
    }
}

/// One model request of `api`.
fn model(
    state: &State,
    api: Api,
    path: &str,
    headers: &HashMap<String, String>,
    body: &str,
) -> Resp {
    state.served.fetch_add(1, Ordering::SeqCst);
    if state
        .unauthorized_armed
        .compare_exchange(true, false, Ordering::SeqCst, Ordering::SeqCst)
        .is_ok()
    {
        let err = r#"{"error":{"message":"Incorrect API key provided","type":"invalid_request_error","code":"invalid_api_key"}}"#;
        return reply(401, Some("application/json"), &[], err.into());
    }
    if fail_this(state, api, body) {
        let err = if api == Api::AnthropicMessages {
            r#"{"type":"error","error":{"type":"api_error","message":"mock failure"}}"#
        } else {
            r#"{"error":{"type":"api_error","message":"mock failure"}}"#
        };
        return reply(500, Some("application/json"), &[], err.into());
    }
    let model = model_of(api, path, body);
    if let Some(events) = perf_reply(state, api, &model, body) {
        return perf_stream(state, events);
    }
    let last = last_user_text(api, body);
    // The fixtures all name their call `toolu_1`; a real call id is unique, and the feed keys tool
    // rows by it, so each scripted reply gets its own.
    let script = journey(state, api, &model, body)
        .or_else(|| {
            let last = last.as_deref()?;
            let (_, fixture) = SCRIPTS.iter().find(|(marker, _)| last.contains(marker))?;
            Some(scripted(state, api, &model, fixture))
        })
        .unwrap_or_else(|| {
            text_sse(
                api,
                &format!("{} (auth {})", state.hello, model_auth(state, api, headers)),
                &model,
            )
        });
    let stall = body.contains(STALL_MARKER)
        && state
            .stall_armed
            .compare_exchange(true, false, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok();
    let pause = Duration::from_millis(state.stall_ms.load(Ordering::SeqCst));
    let events = events(&script);
    let (tx, rx) = mpsc::channel::<Bytes>(64);
    let release = state.stall_release.clone();
    tokio::spawn(async move {
        let mut stalled = false;
        for ev in events {
            let delta = has_text_delta(api, &ev);
            if tx.send(Bytes::from(ev)).await.is_err() {
                return;
            }
            if stall && !stalled && delta {
                stalled = true;
                log::info!(
                    "mock: stalling {} ms after the first text delta",
                    pause.as_millis()
                );
                tokio::select! {
                    _ = tokio::time::sleep(pause) => {}
                    _ = release.notified() => log::info!("mock: stall released"),
                }
            }
        }
    });
    let mut r = Response::new(Either::Right(ChanBody(rx)));
    r.headers_mut()
        .insert("content-type", "text/event-stream".parse().unwrap());
    r.headers_mut()
        .insert("cache-control", "no-cache".parse().unwrap());
    r
}

/// A [`PERF_MARKER`] request's reply events and their pacing, or None: its first reply (the last
/// user text holds the marker), or its closing one (the last message is a perf call's result; its
/// marker is the request's last one before that message).
fn perf_reply(state: &State, api: Api, model: &str, body: &str) -> Option<(Vec<PerfEvent>, u64)> {
    let parse = |c: regex::Captures| -> Option<(usize, usize, u64, String)> {
        Some((
            c[1].parse().ok()?,
            c[2].parse().ok()?,
            c[3].parse().ok()?,
            c[4].to_string(),
        ))
    };
    if let Some(r) = last_tool_result(api, body) {
        if !r.call_id.starts_with(PERF_ID) {
            return None;
        }
        let (first, closing, gap, tag) =
            parse(PERF_RE.captures_iter(&before_last(api, body)).last()?)?;
        return Some((perf_sse(api, &tag, first, closing, &[], model), gap));
    }
    let (first, closing, gap, tag) = parse(PERF_RE.captures(&last_user_text(api, body)?)?)?;
    let calls = if closing == 0 {
        Vec::new()
    } else {
        let id = || {
            format!(
                "{PERF_ID}{}",
                state.calls.fetch_add(1, Ordering::SeqCst) + 1
            )
        };
        let ui = fixture_call(SCRIPTS[1].1)
            .1
            .map(|(_, input)| input)
            .unwrap_or_default();
        vec![
            (
                id(),
                "write".to_string(),
                r#"{"path":"/workspace/perf.md","content":"perf"}"#.to_string(),
            ),
            (id(), "render_ui".to_string(), ui),
            (
                id(),
                "tool_search".to_string(),
                r#"{"query":"perf"}"#.to_string(),
            ),
        ]
    };
    Some((perf_sse(api, &tag, 0, first, &calls, model), gap))
}

/// Streams a perf reply: each event as one chunk, `gap` ms after each text chunk, recording when
/// each chunk was handed to the body and the request's serve time.
fn perf_stream(state: &State, (events, gap): (Vec<PerfEvent>, u64)) -> Resp {
    let t0 = std::time::Instant::now();
    let (tx, rx) = mpsc::channel::<Bytes>(64);
    let log = state.perf.clone();
    tokio::spawn(async move {
        for (ev, index) in events {
            if tx.send(Bytes::from(ev)).await.is_err() {
                return;
            }
            if let Some(i) = index {
                let now = std::time::Instant::now();
                {
                    let mut log = log.lock().unwrap();
                    if log.sent.len() <= i {
                        log.sent.resize(i + 1, None);
                    }
                    log.sent[i] = Some(now);
                }
                tokio::time::sleep(Duration::from_millis(gap)).await;
            }
        }
        log.lock().unwrap().serve.push(t0.elapsed());
    });
    let mut r = Response::new(Either::Right(ChanBody(rx)));
    r.headers_mut()
        .insert("content-type", "text/event-stream".parse().unwrap());
    r.headers_mut()
        .insert("cache-control", "no-cache".parse().unwrap());
    r
}

/// [`auth`], or `ok` too for a live OAuth access token or key (Decision 16).
fn model_auth(state: &State, api: Api, headers: &HashMap<String, String>) -> Auth {
    if state.oauth.bearer_live(headers) {
        Auth::Ok
    } else {
        auth(api, headers)
    }
}

/// The model a request names: its body's `model`, Google's in the path (`models/<m>:...`).
fn model_of(api: Api, path: &str, body: &str) -> String {
    let m = if api == Api::GoogleGenerativeAi {
        path.split_once("/models/")
            .map(|(_, rest)| rest.split(':').next().unwrap_or("").to_string())
    } else {
        serde_json::from_str::<Value>(body)
            .ok()
            .map(|v| api::opt_str(&v, "model"))
    };
    m.filter(|m| !m.is_empty()).unwrap_or_else(|| "mock".into())
}

/// A script's fixture ([`SCRIPTS`]) as `api`'s stream. The fixtures are Anthropic streams: that API
/// gets the fixture itself, every other one its call (the tool and input) in its own shape.
fn scripted(state: &State, api: Api, model: &str, fixture: &str) -> String {
    let id = format!("toolu_s{}", state.calls.fetch_add(1, Ordering::SeqCst) + 1);
    if api == Api::AnthropicMessages {
        return fixture.replace("\"toolu_1\"", &format!("\"{id}\""));
    }
    match fixture_call(fixture) {
        (_, Some((tool, input))) => tool_call_sse(api, &id, &tool, &input, model),
        (text, None) => text_sse(api, &text, model),
    }
}

/// Whether `body` is one of the first [`FAIL_ATTEMPTS`] requests of its [`FAIL_MARKER`] token.
fn fail_this(state: &State, api: Api, body: &str) -> bool {
    let Some(text) = last_user_text(api, body) else {
        return false;
    };
    let Some(token) = FAIL_RE.captures(&text).map(|c| c[1].to_string()) else {
        return false;
    };
    let n = {
        let mut failures = state.failures.lock().unwrap();
        let n = failures.entry(token.clone()).or_insert(0);
        *n += 1;
        *n
    };
    if n > FAIL_ATTEMPTS {
        return false;
    }
    log::info!("mock: failing request {n} of {FAIL_ATTEMPTS} for {token}");
    true
}

/// A journey marker's answer for `body` (see the module doc), in `api`'s stream, or None.
fn journey(state: &State, api: Api, model: &str, body: &str) -> Option<String> {
    let reply = |text: &str| Some(text_sse(api, text, model));
    // A tool result of a `pidroid-call:` call: echo it.
    if let Some(r) = last_tool_result(api, body) {
        if !r.call_id.starts_with(CALL_ID) {
            return None;
        }
        let kind = if r.is_error {
            "Tool error"
        } else {
            "Tool result"
        };
        return reply(&format!("{kind}: {}", echo(&r.text)));
    }
    let text = marker_text(&last_user_text(api, body)?);
    if let Some(c) = CALL_RE.captures(&text) {
        let input = &c[2];
        return match serde_json::from_str::<Value>(input) {
            Ok(v) if v.is_object() => {
                let id = format!(
                    "{CALL_ID}{}",
                    state.calls.fetch_add(1, Ordering::SeqCst) + 1
                );
                Some(tool_call_sse(api, &id, &c[1], input, model))
            }
            Ok(_) => reply("Bad pidroid-call JSON: not a JSON object"),
            Err(e) => reply(&format!("Bad pidroid-call JSON: {}", echo(&e.to_string()))),
        };
    }
    if let Some(c) = PROBE_RE.captures(&text) {
        // The system prompt, the earlier messages (Durable may send a changed section as a
        // message) and any effort marker after it; not the probe's own message, which holds the
        // needle.
        let found = before_last(api, body).contains(c[1].trim());
        return reply(if found {
            "Probe found"
        } else {
            "Probe missing"
        });
    }
    // The needle ends at the first whitespace, so text the turn added after it on the same line (a
    // prompt template's `$1 (MARKER)`, J34) stays outside it.
    if let Some(c) = PROBE_USER_RE.captures(&text) {
        // The user message without every occurrence of the marker and its needle (what the user
        // typed), so only what the turn added around it can hold the needle.
        let needle = c[1].trim();
        let rest = text.replace(&format!("{PROBE_USER_MARKER}{}", &c[1]), "");
        return reply(if rest.contains(needle) {
            "Probe found"
        } else {
            "Probe missing"
        });
    }
    if text.contains(MCP_COUNT_MARKER) {
        return reply(&format!(
            "MCP calls: {}",
            state.mcp_calls.load(Ordering::SeqCst)
        ));
    }
    if text.contains(ATTACH_ECHO_MARKER) {
        let images: Vec<String> = images(api, body)
            .into_iter()
            .map(|(kind, data)| format!("{kind} {}", image_size(&decode_base64(&data))))
            .collect();
        let paths: Vec<&str> = PATH_RE
            .find_iter(&text)
            .map(|m| m.as_str().trim_end_matches(['.', ',', ')']))
            .map(|p| p.rsplit('/').next().unwrap_or(p))
            .collect();
        return reply(&format!(
            "Images: {} ({}). Paths: {}",
            images.len(),
            images.join(", "),
            paths.join(", ")
        ));
    }
    None
}

/// Base64 as Android's lenient decoder read it (line breaks allowed, padding optional); empty when
/// it is not base64.
fn decode_base64(data: &str) -> Vec<u8> {
    let clean: String = data.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let e = base64::engine::general_purpose::STANDARD;
    e.decode(&clean)
        .or_else(|_| {
            base64::engine::general_purpose::STANDARD_NO_PAD.decode(clean.trim_end_matches('='))
        })
        .unwrap_or_default()
}

/// An Anthropic stream fixture's answer text, and its tool call (name and input JSON text) when it
/// has one: how the scripted turns reach every other API.
fn fixture_call(sse: &str) -> (String, Option<(String, String)>) {
    let mut text = String::new();
    let mut name = None;
    let mut json = String::new();
    for line in sse.lines().filter_map(|l| l.strip_prefix("data: ")) {
        let Ok(ev) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        match ev.get("type").and_then(Value::as_str) {
            Some("content_block_start") => {
                let b = &ev["content_block"];
                if b.get("type").and_then(Value::as_str) == Some("tool_use") {
                    name = Some(api::opt_str(b, "name"));
                }
            }
            Some("content_block_delta") => {
                let d = &ev["delta"];
                text.push_str(&api::opt_str(d, "text"));
                json.push_str(&api::opt_str(d, "partial_json"));
            }
            _ => {}
        }
    }
    let input = if serde_json::from_str::<Value>(&json).is_ok_and(|v| v.is_object()) {
        json
    } else {
        "{}".to_string()
    };
    (text, name.map(|n| (n, input)))
}

/// What a test may assert on: whitespace folded, Markdown marks dropped, at most 600 chars.
fn echo(text: &str) -> String {
    let marks = MARKS_RE.replace_all(text, " ");
    SPACES_RE
        .replace_all(&marks, " ")
        .trim()
        .chars()
        .take(600)
        .collect()
}

/// `WxH` of a JPEG (its first SOF marker) or a PNG (IHDR), else `?`.
fn image_size(b: &[u8]) -> String {
    let u16_at = |i: usize| (b[i] as u32) << 8 | b[i + 1] as u32;
    let u32_at = |i: usize| u16_at(i) << 16 | u16_at(i + 2);
    if b.len() > 24 && b[0] == 0x89 && b[1] == b'P' {
        return format!("{}x{}", u32_at(16), u32_at(20));
    }
    if b.len() < 4 || b[0] != 0xFF || b[1] != 0xD8 {
        return "?".into();
    }
    let mut i = 2;
    while i + 9 < b.len() {
        if b[i] != 0xFF {
            return "?".into();
        }
        let marker = b[i + 1];
        if (0xC0..=0xCF).contains(&marker) && ![0xC4, 0xC8, 0xCC].contains(&marker) {
            return format!("{}x{}", u16_at(i + 7), u16_at(i + 5));
        }
        i += 2 + u16_at(i + 2) as usize;
    }
    "?".into()
}

/// A stream's SSE events, each ending `\n\n`.
fn events(sse: &str) -> Vec<String> {
    sse.split("\n\n")
        .filter(|e| !e.trim().is_empty())
        .map(|e| format!("{e}\n\n"))
        .collect()
}

/// The text journey markers are read from: `text`, or for a surface's action turn
/// (`<ui_action>{json}</ui_action>`, see the module doc) the action's `userMessage` (empty when it
/// has none or the frame does not parse).
fn marker_text(text: &str) -> String {
    let framed = text.trim();
    let Some(inner) = framed
        .strip_prefix("<ui_action>")
        .and_then(|f| f.strip_suffix("</ui_action>"))
    else {
        return text.to_string();
    };
    serde_json::from_str::<Value>(inner)
        .ok()
        .and_then(|v| {
            v.pointer("/a2ui/messages/0/action")
                .filter(|a| a.is_object())
                .map(|a| api::opt_str(a, "userMessage"))
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn echo_folds_and_drops_marks() {
        assert_eq!(
            echo("  **a**\t\n`b` <c> [d]|e~f\\g_h#  "),
            "a b c d e f g h"
        );
        assert_eq!(echo(&"x".repeat(700)).len(), 600);
    }

    #[test]
    fn image_sizes() {
        let mut jpeg = vec![
            0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 0, 0, 0xFF, 0xC0, 0, 17, 8, 0, 2, 0, 3,
        ];
        jpeg.extend_from_slice(&[0; 12]);
        assert_eq!(image_size(&jpeg), "3x2");
        assert_eq!(image_size(b"nope"), "?");
        assert_eq!(image_size(&[]), "?");
    }

    #[test]
    fn hello_and_fixture_calls() {
        assert_eq!(fixture_call(HELLO_SSE), ("Hello there.".to_string(), None));
        let (_, call) = fixture_call(SCRIPTS[0].1);
        let (tool, input) = call.unwrap();
        assert_eq!(tool, "write");
        assert!(input.contains("/files/notes.md"), "{input}");
    }

    #[test]
    fn marker_text_reads_ui_actions() {
        assert_eq!(marker_text("plain"), "plain");
        let framed = r#" <ui_action>{"a2ui":{"messages":[{"action":{"userMessage":"pidroid-call:x {}"}}]}}</ui_action> "#;
        assert_eq!(marker_text(framed), "pidroid-call:x {}");
        assert_eq!(marker_text("<ui_action>nope</ui_action>"), "");
    }
}
