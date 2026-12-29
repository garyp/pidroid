//! Scripted chunked HTTP/1.1 test server; the MCP test server ([`McpTestServer`]); the debug mock
//! model server ([`mock_provider`]), with its sign-in servers and its MCP authorization server
//! (`mock_provider::McpOAuthConfig`); the npm registry ([`MockRegistry`]).
mod mcp;
pub mod mock_provider;
mod registry;
pub use mcp::{McpTestConfig, McpTestServer};
pub use registry::{MockRegistry, Served};

use bytes::Bytes;
use http_body_util::BodyExt;
use hyper::body::{Body, Frame, Incoming};
use hyper::header::{HeaderName, HeaderValue};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use std::collections::HashMap;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::task::JoinSet;

pub enum Step {
    Status(u16),
    Header(&'static str, String),
    Chunk(Vec<u8>),
    Sleep(Duration),
    /// Waits until the `Notify` is notified (`notify_one` before the wait counts), then goes on.
    Gate(Arc<tokio::sync::Notify>),
    Redirect(u16, String),
    End,
}

#[derive(Clone, Debug)]
pub struct Recorded {
    pub method: String,
    pub path: String,
    /// The request URI's query, without the `?` (empty when it has none).
    pub query: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

type Routes = HashMap<&'static str, Vec<Vec<Step>>>;

struct Shared {
    routes: Routes,
    counts: Mutex<HashMap<&'static str, usize>>,
    recorded: Mutex<Vec<Recorded>>,
}

/// Request body whose frames are fed through a channel, so each scripted chunk is its own frame.
pub(crate) struct ChanBody(pub(crate) mpsc::Receiver<Bytes>);

impl Body for ChanBody {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        self.0.poll_recv(cx).map(|o| o.map(|b| Ok(Frame::data(b))))
    }
}

pub struct ScriptedServer {
    addr: SocketAddr,
    shared: Arc<Shared>,
    accept: tokio::task::AbortHandle,
}

impl ScriptedServer {
    pub async fn start(routes: Vec<(&'static str, Vec<Vec<Step>>)>) -> Self {
        Self::start_with(|_| routes).await
    }

    /// Like [`start`](Self::start), with the routes built from the server's own origin (for a
    /// script that names itself, such as an absolute redirect).
    pub async fn start_with(
        routes: impl FnOnce(&str) -> Vec<(&'static str, Vec<Vec<Step>>)>,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local_addr");
        let routes = routes(&format!("http://{addr}"));
        let shared = Arc::new(Shared {
            routes: routes.into_iter().collect(),
            counts: Mutex::new(HashMap::new()),
            recorded: Mutex::new(Vec::new()),
        });
        let sh = shared.clone();
        let accept = tokio::spawn(async move {
            // Dropping the JoinSet (when this task is aborted) aborts open connections too.
            let mut conns = JoinSet::new();
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    continue;
                };
                let sh = sh.clone();
                conns.spawn(async move {
                    let svc = service_fn(move |req| handle(sh.clone(), req));
                    let _ = http1::Builder::new()
                        .serve_connection(TokioIo::new(stream), svc)
                        .await;
                });
            }
        })
        .abort_handle();
        Self {
            addr,
            shared,
            accept,
        }
    }

    pub fn origin(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn requests(&self) -> Vec<Recorded> {
        self.shared.recorded.lock().unwrap().clone()
    }
}

impl Drop for ScriptedServer {
    fn drop(&mut self) {
        self.accept.abort();
    }
}

async fn handle(sh: Arc<Shared>, req: Request<Incoming>) -> Result<Response<ChanBody>, Infallible> {
    let (parts, body) = req.into_parts();
    let body = body
        .collect()
        .await
        .map(|c| c.to_bytes())
        .unwrap_or_default();
    let path = parts.uri.path().to_string();
    sh.recorded.lock().unwrap().push(Recorded {
        method: parts.method.to_string(),
        path: path.clone(),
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

    let (tx, rx) = mpsc::channel::<Bytes>(64);
    let Some((key, scripts)) = sh
        .routes
        .get_key_value(path.as_str())
        .filter(|(_, s)| !s.is_empty())
    else {
        let mut r = Response::new(ChanBody(rx));
        *r.status_mut() = StatusCode::NOT_FOUND;
        return Ok(r);
    };
    let n = {
        let mut counts = sh.counts.lock().unwrap();
        let c = counts.entry(*key).or_insert(0);
        let n = *c;
        *c += 1;
        n
    };
    let script = &scripts[n.min(scripts.len() - 1)];

    let mut status = StatusCode::OK;
    let mut headers: Vec<(&'static str, String)> = Vec::new();
    let mut rest = script.iter().peekable();
    while let Some(step) = rest.peek() {
        match step {
            Step::Status(s) => status = StatusCode::from_u16(*s).expect("valid status"),
            Step::Header(k, v) => headers.push((k, v.clone())),
            Step::Redirect(s, loc) => {
                status = StatusCode::from_u16(*s).expect("valid status");
                headers.push(("location", loc.clone()));
            }
            _ => break,
        }
        rest.next();
    }
    if !headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("content-type"))
    {
        headers.push(("content-type", "text/event-stream".into()));
    }
    let mut resp = Response::new(ChanBody(rx));
    *resp.status_mut() = status;
    for (k, v) in headers {
        resp.headers_mut().append(
            HeaderName::from_static(k),
            HeaderValue::from_str(&v).expect("valid header value"),
        );
    }

    // Remaining steps run after the head is sent; dropping tx ends the body.
    let tail: Vec<Step> = rest
        .map(|s| match s {
            Step::Chunk(b) => Step::Chunk(b.clone()),
            Step::Sleep(d) => Step::Sleep(*d),
            Step::Gate(n) => Step::Gate(n.clone()),
            _ => Step::End,
        })
        .collect();
    tokio::spawn(async move {
        for step in tail {
            match step {
                Step::Chunk(b) => {
                    if tx.send(Bytes::from(b)).await.is_err() {
                        return;
                    }
                }
                Step::Sleep(d) => tokio::time::sleep(d).await,
                Step::Gate(n) => n.notified().await,
                _ => return,
            }
        }
    });
    Ok(resp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    async fn raw(server: &ScriptedServer, req: &str) -> TcpStream {
        let addr = server.origin().trim_start_matches("http://").to_string();
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(req.as_bytes()).await.unwrap();
        s
    }

    async fn read_all(mut s: TcpStream) -> String {
        let mut v = Vec::new();
        s.read_to_end(&mut v).await.unwrap();
        String::from_utf8_lossy(&v).into_owned()
    }

    const GET: &str = "GET /s HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n";

    #[tokio::test]
    async fn chunks_and_pauses_are_exact() {
        let server = ScriptedServer::start(vec![(
            "/s",
            vec![vec![
                Step::Chunk(b"ab".to_vec()),
                Step::Sleep(Duration::from_millis(300)),
                Step::Chunk(b"cd".to_vec()),
                Step::End,
            ]],
        )])
        .await;
        let t0 = Instant::now();
        let mut s = raw(&server, GET).await;
        let mut acc = Vec::new();
        let mut buf = [0u8; 1024];
        let mut t_ab = None;
        let mut t_cd = None;
        while t_cd.is_none() {
            let n = s.read(&mut buf).await.unwrap();
            assert!(n > 0, "closed early: {:?}", String::from_utf8_lossy(&acc));
            acc.extend_from_slice(&buf[..n]);
            let text = String::from_utf8_lossy(&acc).into_owned();
            if t_ab.is_none() && text.contains("2\r\nab\r\n") {
                t_ab = Some(t0.elapsed());
            }
            if text.contains("2\r\ncd\r\n") {
                t_cd = Some(t0.elapsed());
            }
        }
        let (ab, cd) = (t_ab.unwrap(), t_cd.unwrap());
        assert!(ab < Duration::from_millis(100), "ab at {ab:?}");
        assert!(cd - ab >= Duration::from_millis(290), "gap {:?}", cd - ab);
        let head = String::from_utf8_lossy(&acc).to_lowercase();
        assert!(head.contains("200 ok"));
        assert!(head.contains("content-type: text/event-stream"));
        assert!(head.contains("transfer-encoding: chunked"));
    }

    #[tokio::test]
    async fn script_selected_by_request_number_with_clamping() {
        let server = ScriptedServer::start(vec![(
            "/s",
            vec![
                vec![Step::Status(201), Step::Chunk(b"one".to_vec()), Step::End],
                vec![Step::Chunk(b"two".to_vec()), Step::End],
            ],
        )])
        .await;
        let mut out = Vec::new();
        for _ in 0..3 {
            out.push(read_all(raw(&server, GET).await).await);
        }
        assert!(out[0].contains("201") && out[0].contains("one"));
        assert!(out[1].contains("200") && out[1].contains("two"));
        assert!(out[2].contains("200") && out[2].contains("two"));
    }

    #[tokio::test]
    async fn routes_ignore_query_and_requests_are_recorded() {
        let server = ScriptedServer::start(vec![(
            "/v1/messages",
            vec![vec![Step::Redirect(302, "/elsewhere".into())]],
        )])
        .await;
        let req = "POST /v1/messages?beta=true HTTP/1.1\r\nhost: x\r\nX-Api-Key: k\r\ncontent-length: 2\r\nconnection: close\r\n\r\nhi";
        let resp = read_all(raw(&server, req).await).await.to_lowercase();
        assert!(resp.contains("302"), "{resp}");
        assert!(resp.contains("location: /elsewhere"), "{resp}");
        let recs = server.requests();
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].method, "POST");
        assert_eq!(recs[0].path, "/v1/messages");
        assert_eq!(recs[0].query, "beta=true");
        assert_eq!(recs[0].body, b"hi");
        assert!(recs[0].headers.contains(&("x-api-key".into(), "k".into())));
    }
}
