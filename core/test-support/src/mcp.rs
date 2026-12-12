//! A scripted MCP server over Streamable HTTP (spec 2025-11-25, `basic/transports.mdx`), for the MCP tests
//! (plan 2e). Hand-written, not `rmcp`, so a test controls the bytes: JSON or SSE answers, paging, session expiry,
//! a status for every request.
use crate::Recorded;
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{json, Value};
use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use tokio::task::JoinSet;

/// The protocol revision the server answers `initialize` with.
const PROTOCOL: &str = "2025-11-25";
/// The stateless revision ([`McpTestConfig::stateless`]).
const STATELESS: &str = "2026-07-28";

#[derive(Clone, Debug, Default)]
pub struct McpTestConfig {
    /// The `tools` of `tools/list`, as MCP `Tool` objects. The tools `echo`, `note`, `search`, `find`, `read`, `big`,
    /// `fail` and `garbage` are callable whether or not they are listed: `note` answers `noted <text>`, `find`
    /// `1. <query> page` (Anytype's small tier: handles, not object ids), `read` `<object> body`, `garbage` a body
    /// that is not JSON. A test that lists `find` or `read` marks them `annotations.readOnlyHint: true` itself.
    pub tools: Vec<Value>,
    /// `tools/list` answers as one `text/event-stream` event instead of JSON.
    pub list_as_sse: bool,
    /// `tools/call` answers as one `text/event-stream` event instead of JSON.
    pub call_as_sse: bool,
    /// Issue an `Mcp-Session-Id` on `initialize` and require it afterwards (404 when it is not the live one).
    pub session: bool,
    /// Require `Authorization: Bearer <token>`; 401 otherwise.
    pub require_bearer: Option<String>,
    /// The `WWW-Authenticate` value of that 401 (`require_bearer`); `None`: the 401 has none.
    pub challenge: Option<String>,
    /// Tools per `tools/list` page; the rest follow `nextCursor`. `None`: one page.
    pub page_size: Option<usize>,
    /// The `instructions` of the `initialize` result.
    pub instructions: Option<String>,
    /// Speak the stateless revision (MCP 2026-07-28): `initialize` answers with it, so pi-mcp asks
    /// `server/discover` and then sends `Mcp-Method` / `Mcp-Name` / `Mcp-Param-*` headers; a request whose
    /// `Mcp-Method` is not its method gets a 400 header-mismatch error (-32020).
    pub stateless: bool,
    /// The endpoint's path; `None`: `/mcp`. Anytype's is `/mcp/<tier>`.
    pub path: Option<String>,
    /// Answer 403 (after recording it) to any request that carries an `Origin` header, as Anytype's server does;
    /// [`McpTestServer::origin_rejections`] counts them.
    pub reject_origin: bool,
}

struct Shared {
    cfg: McpTestConfig,
    /// The served `tools` and `instructions`: the config's, until [`McpTestServer::set_tools`] or
    /// [`McpTestServer::set_instructions`] changes them (a "rug pull").
    tools: Mutex<Vec<Value>>,
    instructions: Mutex<Option<String>>,
    recorded: Mutex<Vec<Recorded>>,
    calls: Mutex<Vec<(String, Value)>>,
    /// The live session id; `None` before the first `initialize` and after `expire_session`.
    session: Mutex<Option<String>>,
    sessions_issued: Mutex<u64>,
    status: Mutex<Option<u16>>,
    /// Every `tools/call` answers this status with this `WWW-Authenticate` ([`McpTestServer::set_call_challenge`]).
    call_challenge: Mutex<Option<(u16, String)>>,
    /// While `true`, a `tools/call` is recorded and then waits before it is answered.
    hold: tokio::sync::watch::Sender<bool>,
    /// The bearer token required: the config's `require_bearer`, until [`McpTestServer::set_bearer`].
    bearer: Mutex<Option<String>>,
    /// Requests answered 403 for their `Origin` header ([`McpTestConfig::reject_origin`]).
    origin_rejections: Mutex<u64>,
}

pub struct McpTestServer {
    addr: SocketAddr,
    shared: Arc<Shared>,
    /// `None` once [`Self::stop`]ped.
    accept: Option<tokio::task::JoinHandle<()>>,
    /// An aborted accept task that may not have dropped its listener yet.
    stopping: Option<tokio::task::JoinHandle<()>>,
}

impl McpTestServer {
    pub async fn start(cfg: McpTestConfig) -> Self {
        let shared = Arc::new(Shared {
            tools: Mutex::new(cfg.tools.clone()),
            instructions: Mutex::new(cfg.instructions.clone()),
            bearer: Mutex::new(cfg.require_bearer.clone()),
            cfg,
            recorded: Mutex::new(Vec::new()),
            calls: Mutex::new(Vec::new()),
            session: Mutex::new(None),
            sessions_issued: Mutex::new(0),
            status: Mutex::new(None),
            call_challenge: Mutex::new(None),
            hold: tokio::sync::watch::Sender::new(false),
            origin_rejections: Mutex::new(0),
        });
        let (addr, accept) = listen(shared.clone()).await;
        Self {
            addr,
            shared,
            accept: Some(accept),
            stopping: None,
        }
    }

    /// Stops listening (open connections are closed too). The abort is asynchronous: the port is released once the
    /// runtime drops the accept task, which [`Self::restart_on_new_port`] waits for.
    pub fn stop(&mut self) {
        if let Some(a) = self.accept.take() {
            a.abort();
            self.stopping = Some(a);
        }
    }

    /// [`Self::stop`], then waits until the listener is dropped: a connect to its port is refused
    /// from then on (unless something else binds it).
    pub async fn stop_and_wait(&mut self) {
        self.stop();
        if let Some(t) = self.stopping.take() {
            let _ = t.await;
        }
    }

    /// Stops listening on the current port and serves the same state (tools, recordings, session) on a new one, as
    /// Anytype does when its account restarts.
    pub async fn restart_on_new_port(&mut self) {
        let old = self.addr;
        // Abort is asynchronous: wait until the old listener is dropped, so its port is free.
        self.stop_and_wait().await;
        loop {
            let (addr, accept) = listen(self.shared.clone()).await;
            if addr != old {
                self.addr = addr;
                self.accept = Some(accept);
                return;
            }
            accept.abort();
        }
    }

    /// From now on `Authorization: Bearer <token>` is required (`None`: nothing is).
    pub fn set_bearer(&self, token: Option<String>) {
        *self.shared.bearer.lock().unwrap() = token;
    }

    /// How many requests were answered 403 for an `Origin` header.
    pub fn origin_rejections(&self) -> u64 {
        *self.shared.origin_rejections.lock().unwrap()
    }

    pub fn origin(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// The endpoint: `<origin>/mcp` (or the configured [`McpTestConfig::path`]).
    pub fn url(&self) -> String {
        format!("{}{}", self.origin(), self.shared.path())
    }

    /// The listening port.
    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// Every request received, in order (a request answered by `set_status` included).
    pub fn requests(&self) -> Vec<Recorded> {
        self.shared.recorded.lock().unwrap().clone()
    }

    /// Each `tools/call` that reached the tool, as `(name, arguments)`.
    pub fn calls(&self) -> Vec<(String, Value)> {
        self.shared.calls.lock().unwrap().clone()
    }

    /// The live session ends: the next request carrying its id gets 404, and the next `initialize` starts a new one.
    pub fn expire_session(&self) {
        *self.shared.session.lock().unwrap() = None;
    }

    /// While `held`, each `tools/call` is recorded (in [`Self::calls`]) and then not answered until the hold ends.
    pub fn hold_calls(&self, held: bool) {
        self.shared.hold.send_replace(held);
    }

    /// From now on `tools/list` serves `tools`.
    pub fn set_tools(&self, tools: Vec<Value>) {
        *self.shared.tools.lock().unwrap() = tools;
    }

    /// From now on `initialize` (and `server/discover`) answers with `instructions`.
    pub fn set_instructions(&self, instructions: Option<String>) {
        *self.shared.instructions.lock().unwrap() = instructions;
    }

    /// Every request answers `status` (an empty body) until called with `None`.
    pub fn set_status(&self, status: Option<u16>) {
        *self.shared.status.lock().unwrap() = status;
    }

    /// Every `tools/call` (recorded, not run) answers `status` with `WWW-Authenticate: <challenge>` and an empty
    /// body until called with `None`: e.g. a 403 `insufficient_scope` step-up.
    pub fn set_call_challenge(&self, answer: Option<(u16, String)>) {
        *self.shared.call_challenge.lock().unwrap() = answer;
    }
}

impl Drop for McpTestServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Listens on a new loopback port and serves `sh` there until the returned handle is aborted.
async fn listen(sh: Arc<Shared>) -> (SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let accept = tokio::spawn(async move {
        // Dropping the JoinSet (when this task is aborted) aborts open connections too.
        let mut conns = JoinSet::new();
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                continue;
            };
            let sh = sh.clone();
            conns.spawn(async move {
                let svc = service_fn(move |req| {
                    let sh = sh.clone();
                    async move { Ok::<_, Infallible>(handle(&sh, req).await) }
                });
                let _ = http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), svc)
                    .await;
            });
        }
    });
    (addr, accept)
}

impl Shared {
    fn path(&self) -> &str {
        self.cfg.path.as_deref().unwrap_or("/mcp")
    }
}

fn reply(status: u16, content_type: Option<&str>, body: String) -> Response<Full<Bytes>> {
    let mut r = Response::new(Full::new(Bytes::from(body)));
    *r.status_mut() = StatusCode::from_u16(status).unwrap();
    if let Some(ct) = content_type {
        r.headers_mut().insert("content-type", ct.parse().unwrap());
    }
    r
}

/// One JSON-RPC message as the HTTP body: JSON, or one SSE event (`transports.mdx` L96–103).
fn message(sse: bool, msg: Value) -> Response<Full<Bytes>> {
    if sse {
        reply(
            200,
            Some("text/event-stream"),
            format!("event: message\ndata: {msg}\n\n"),
        )
    } else {
        reply(200, Some("application/json"), msg.to_string())
    }
}

fn result(id: &Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn error(id: &Value, code: i64, text: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": text}})
}

async fn handle(sh: &Shared, req: Request<Incoming>) -> Response<Full<Bytes>> {
    let (parts, body) = req.into_parts();
    let body = body
        .collect()
        .await
        .map(|c| c.to_bytes())
        .unwrap_or_default();
    let header = |name: &str| {
        parts
            .headers
            .get(name)
            .map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned())
    };
    sh.recorded.lock().unwrap().push(Recorded {
        method: parts.method.to_string(),
        path: parts.uri.path().to_string(),
        query: parts.uri.query().unwrap_or_default().to_string(),
        headers: parts
            .headers
            .iter()
            .map(|(k, v)| {
                (
                    k.as_str().to_lowercase(),
                    String::from_utf8_lossy(v.as_bytes()).into_owned(),
                )
            })
            .collect(),
        body: body.to_vec(),
    });

    if sh.cfg.reject_origin && parts.headers.contains_key("origin") {
        *sh.origin_rejections.lock().unwrap() += 1;
        return reply(403, None, String::new());
    }
    if let Some(status) = *sh.status.lock().unwrap() {
        return reply(status, None, String::new());
    }
    if parts.uri.path() != sh.path() {
        return reply(404, None, String::new());
    }
    let bearer = sh.bearer.lock().unwrap().clone();
    if let Some(token) = &bearer {
        if header("authorization").as_deref() != Some(format!("Bearer {token}").as_str()) {
            let mut r = reply(401, None, String::new());
            if let Some(c) = &sh.cfg.challenge {
                r.headers_mut()
                    .insert("www-authenticate", c.parse().expect("valid challenge"));
            }
            return r;
        }
    }
    let live = sh.session.lock().unwrap().clone();
    let session_ok = !sh.cfg.session || (live.is_some() && header("mcp-session-id") == live);
    match parts.method {
        Method::DELETE => {
            if !session_ok {
                return reply(404, None, String::new());
            }
            *sh.session.lock().unwrap() = None;
            return reply(200, None, String::new());
        }
        Method::POST => {}
        // No server-to-client stream (`transports.mdx`: 405 when the server offers none).
        _ => return reply(405, None, String::new()),
    }
    let Ok(msg) = serde_json::from_slice::<Value>(&body) else {
        return message(false, error(&Value::Null, -32700, "parse error"));
    };
    let method = msg["method"].as_str().unwrap_or_default();
    let id = msg.get("id").cloned();
    let Some(id) = id else {
        // A notification (or a response): accepted (`transports.mdx` L96).
        if !session_ok && method != "notifications/initialized" {
            return reply(404, None, String::new());
        }
        return reply(202, None, String::new());
    };
    if sh.cfg.stateless && method != "initialize" && header("mcp-method").as_deref() != Some(method)
    {
        return reply(
            400,
            Some("application/json"),
            error(&id, -32020, "Mcp-Method does not match the body").to_string(),
        );
    }
    if sh.cfg.stateless && method == "server/discover" {
        let mut out = json!({
            "supportedVersions": [STATELESS],
            "capabilities": {"tools": {}},
            "_meta": {"io.modelcontextprotocol/serverInfo": {"name": "pidroid-test-mcp", "version": "1.0.0"}},
        });
        if let Some(i) = sh.instructions.lock().unwrap().clone() {
            out["instructions"] = json!(i);
        }
        return message(false, result(&id, out));
    }
    if method == "initialize" {
        let mut out = result(
            &id,
            json!({
                "protocolVersion": if sh.cfg.stateless { STATELESS } else { PROTOCOL },
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {"name": "pidroid-test-mcp", "version": "1.0.0"},
                "instructions": sh.instructions.lock().unwrap().clone(),
            }),
        );
        if sh.instructions.lock().unwrap().is_none() {
            out["result"]
                .as_object_mut()
                .unwrap()
                .remove("instructions");
        }
        let mut r = message(false, out);
        if sh.cfg.session {
            let n = {
                let mut n = sh.sessions_issued.lock().unwrap();
                *n += 1;
                *n
            };
            let sid = format!("test-session-{n}");
            *sh.session.lock().unwrap() = Some(sid.clone());
            r.headers_mut()
                .insert("mcp-session-id", sid.parse().unwrap());
        }
        return r;
    }
    if !session_ok {
        return reply(404, None, String::new());
    }
    if method == "tools/call" {
        if let Some((status, challenge)) = sh.call_challenge.lock().unwrap().clone() {
            let mut r = reply(status, None, String::new());
            r.headers_mut().insert(
                "www-authenticate",
                challenge.parse().expect("valid challenge"),
            );
            return r;
        }
    }
    match method {
        "ping" => message(false, result(&id, json!({}))),
        "tools/list" => {
            let tools = sh.tools.lock().unwrap().clone();
            let start = msg["params"]["cursor"]
                .as_str()
                .and_then(|c| c.parse::<usize>().ok())
                .unwrap_or(0)
                .min(tools.len());
            let end = sh
                .cfg
                .page_size
                .map_or(tools.len(), |n| (start + n.max(1)).min(tools.len()));
            let mut out = json!({"tools": tools[start..end]});
            if end < tools.len() {
                out["nextCursor"] = json!(end.to_string());
            }
            message(sh.cfg.list_as_sse, result(&id, out))
        }
        "tools/call" => {
            let name = msg["params"]["name"].as_str().unwrap_or_default();
            let args = msg["params"]["arguments"].clone();
            sh.calls
                .lock()
                .unwrap()
                .push((name.to_string(), args.clone()));
            let mut hold = sh.hold.subscribe();
            let _ = hold.wait_for(|held| !held).await;
            let out = match name {
                "echo" => {
                    let text = args["text"].as_str().unwrap_or_default();
                    result(&id, json!({"content": [{"type": "text", "text": text}]}))
                }
                "note" => {
                    let text = args["text"].as_str().unwrap_or_default();
                    result(
                        &id,
                        json!({"content": [{"type": "text", "text": format!("noted {text}")}]}),
                    )
                }
                "search" => {
                    let query = args["query"].as_str().unwrap_or_default();
                    result(
                        &id,
                        json!({"content": [{"type": "text", "text": format!("docs found {query}")}]}),
                    )
                }
                // Anytype's small tier's `find` (handles, not object ids) and `read`.
                "find" => {
                    let query = args["query"].as_str().unwrap_or_default();
                    result(
                        &id,
                        json!({"content": [{"type": "text", "text": format!("1. {query} page")}]}),
                    )
                }
                "read" => {
                    let object = args["object"].as_str().unwrap_or_default();
                    result(
                        &id,
                        json!({"content": [{"type": "text", "text": format!("{object} body")}]}),
                    )
                }
                "garbage" => return reply(200, Some("application/json"), "{not json".into()),
                "big" => {
                    let n = args["bytes"].as_u64().unwrap_or(0) as usize;
                    result(
                        &id,
                        json!({"content": [{"type": "text", "text": "x".repeat(n)}]}),
                    )
                }
                "fail" => result(
                    &id,
                    json!({"content": [{"type": "text", "text": "the tool failed"}], "isError": true}),
                ),
                other => error(&id, -32602, &format!("unknown tool: {other}")),
            };
            message(sh.cfg.call_as_sse, out)
        }
        other => message(
            false,
            error(&id, -32601, &format!("method not found: {other}")),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    /// One HTTP exchange: `(status line, headers + body)` of the raw answer.
    async fn exchange(server: &McpTestServer, method: &str, extra: &str, body: &str) -> String {
        let addr = server.origin().trim_start_matches("http://").to_string();
        let mut s = TcpStream::connect(addr).await.unwrap();
        let req = format!(
            "{method} /mcp HTTP/1.1\r\nhost: x\r\nconnection: close\r\n{extra}content-length: {}\r\n\r\n{body}",
            body.len()
        );
        s.write_all(req.as_bytes()).await.unwrap();
        let mut v = Vec::new();
        s.read_to_end(&mut v).await.unwrap();
        String::from_utf8_lossy(&v).into_owned()
    }

    fn rpc(id: u32, method: &str, params: Value) -> String {
        json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string()
    }

    fn tool(name: &str) -> Value {
        json!({"name": name, "inputSchema": {"type": "object"}})
    }

    #[tokio::test]
    async fn pages_sessions_and_statuses() {
        let server = McpTestServer::start(McpTestConfig {
            tools: vec![tool("echo"), tool("b"), tool("c")],
            session: true,
            page_size: Some(2),
            list_as_sse: true,
            ..Default::default()
        })
        .await;
        let init = exchange(&server, "POST", "", &rpc(1, "initialize", json!({}))).await;
        assert!(
            init.contains("200") && init.contains("2025-11-25"),
            "{init}"
        );
        assert!(init
            .to_lowercase()
            .contains("mcp-session-id: test-session-1"));
        let sid = "mcp-session-id: test-session-1\r\n";
        let p1 = exchange(&server, "POST", sid, &rpc(2, "tools/list", json!({}))).await;
        assert!(
            p1.contains("text/event-stream") && p1.contains(r#""nextCursor":"2""#),
            "{p1}"
        );
        let p2 = exchange(
            &server,
            "POST",
            sid,
            &rpc(3, "tools/list", json!({"cursor": "2"})),
        )
        .await;
        assert!(
            p2.contains(r#""name":"c""#) && !p2.contains("nextCursor"),
            "{p2}"
        );
        let note = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        assert!(exchange(&server, "POST", sid, note).await.contains("202"));
        let hi = rpc(
            4,
            "tools/call",
            json!({"name": "echo", "arguments": {"text": "hi"}}),
        );
        assert!(exchange(&server, "POST", sid, &hi)
            .await
            .contains(r#""text":"hi""#));
        assert_eq!(
            server.calls(),
            vec![("echo".to_string(), json!({"text": "hi"}))]
        );
        server.expire_session();
        assert!(exchange(&server, "POST", sid, &rpc(5, "ping", json!({})))
            .await
            .contains("404"));
        server.set_status(Some(503));
        assert!(
            exchange(&server, "POST", "", &rpc(6, "initialize", json!({})))
                .await
                .contains("503")
        );
        server.set_status(None);
        let again = exchange(&server, "POST", "", &rpc(7, "initialize", json!({}))).await;
        assert!(
            again
                .to_lowercase()
                .contains("mcp-session-id: test-session-2"),
            "{again}"
        );
        assert_eq!(server.requests().len(), 8);
    }

    #[tokio::test]
    async fn bearer_and_big_and_fail() {
        let server = McpTestServer::start(McpTestConfig {
            require_bearer: Some("tok".into()),
            ..Default::default()
        })
        .await;
        let big = rpc(
            1,
            "tools/call",
            json!({"name": "big", "arguments": {"bytes": 5}}),
        );
        assert!(exchange(&server, "POST", "", &big).await.contains("401"));
        let auth = "authorization: Bearer tok\r\n";
        assert!(exchange(&server, "POST", auth, &big)
            .await
            .contains(r#""text":"xxxxx""#));
        let fail = rpc(2, "tools/call", json!({"name": "fail", "arguments": {}}));
        assert!(exchange(&server, "POST", auth, &fail)
            .await
            .contains(r#""isError":true"#));
        assert!(exchange(&server, "GET", auth, "").await.contains("405"));
    }

    #[tokio::test]
    async fn challenge_on_401() {
        let challenge =
            r#"Bearer resource_metadata="https://mcp.test/.well-known/oauth-protected-resource""#;
        let server = McpTestServer::start(McpTestConfig {
            require_bearer: Some("tok".into()),
            challenge: Some(challenge.into()),
            ..Default::default()
        })
        .await;
        let init = rpc(1, "initialize", json!({}));
        let out = exchange(&server, "POST", "", &init).await;
        assert!(out.starts_with("HTTP/1.1 401"), "{out}");
        assert!(
            out.to_lowercase()
                .contains(&format!("www-authenticate: {}", challenge.to_lowercase())),
            "{out}"
        );
        // Without a configured challenge the 401 has none.
        let plain = McpTestServer::start(McpTestConfig {
            require_bearer: Some("tok".into()),
            ..Default::default()
        })
        .await;
        let out = exchange(&plain, "POST", "", &init).await;
        assert!(
            out.starts_with("HTTP/1.1 401") && !out.to_lowercase().contains("www-authenticate"),
            "{out}"
        );
    }
}
