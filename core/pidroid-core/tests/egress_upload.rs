//! Request bodies sent as they come (`fetch_open` with `body: {"stream": true}`, `fetch_write`), and the timeout
//! that ends a request only when nothing moves (egress/upload.rs).

use std::collections::HashMap;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use http_body_util::{BodyExt, Full, StreamBody};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper::{Request, Response};
use pidroid_core::broker::{ApprovalAnswer, ApprovalId, Broker, GateVerdict, GrantScope};
use pidroid_core::egress::routes::{EgressRoutes, ModelRoute};
use pidroid_core::egress::{Egress, EgressConfig};
use pidroid_core::gateway::{BudgetLimits, ModelBudget};
use pidroid_core::policy::{AuditKind, PolicyStore, RecordingSink};
use pidroid_core::runtime::{HostFn, Message, RuntimeHandle, RuntimeLimits};
use serde_json::{json, Value};

use crate::common::gate::eventually;
use crate::common::granted_broker;

const MIB: usize = 1 << 20;

/// What the server does with a request, by its path.
#[derive(Clone, Copy, PartialEq)]
enum Does {
    /// Reads the whole body, then answers 200.
    Reads,
    /// Answers with the status and leaves the body unread.
    Answers(u16, Option<&'static str>),
    /// Sends the head of a 200 at once, and its content once it has read the body.
    AnswersThenReads,
    /// Reads the body and never answers.
    ReadsAndHangs,
    /// Reads nothing and never answers.
    Hangs,
}

#[derive(Default)]
struct Seen {
    /// Requests, as method, path and `content-length`.
    requests: Mutex<Vec<(String, String, Option<String>)>>,
    bytes: AtomicU64,
    /// The last bytes that came, for looking at what was sent.
    text: Mutex<Vec<u8>>,
}

struct Server {
    origin: String,
    seen: Arc<Seen>,
}

impl Server {
    async fn start(routes: &[(&'static str, Does)]) -> Self {
        let routes: HashMap<&'static str, Does> = routes.iter().copied().collect();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr: SocketAddr = listener.local_addr().unwrap();
        let seen = Arc::new(Seen::default());
        let all = seen.clone();
        tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let (routes, seen) = (routes.clone(), all.clone());
                tokio::spawn(async move {
                    let service = service_fn(move |req: Request<Incoming>| {
                        let does = routes[req.uri().path()];
                        answer(req, does, seen.clone())
                    });
                    let _ = hyper::server::conn::http1::Builder::new()
                        .serve_connection(hyper_util::rt::TokioIo::new(stream), service)
                        .await;
                });
            }
        });
        Self {
            origin: format!("http://{addr}"),
            seen,
        }
    }

    fn bytes(&self) -> u64 {
        self.seen.bytes.load(Ordering::SeqCst)
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.seen.text.lock().unwrap()).into_owned()
    }

    fn requests(&self) -> Vec<(String, String, Option<String>)> {
        self.seen.requests.lock().unwrap().clone()
    }
}

type Answer = http_body_util::combinators::BoxBody<Bytes, Infallible>;

async fn answer(
    req: Request<Incoming>,
    does: Does,
    seen: Arc<Seen>,
) -> Result<Response<Answer>, Infallible> {
    let length = req.headers().get("content-length");
    seen.requests.lock().unwrap().push((
        req.method().to_string(),
        req.uri().path().to_owned(),
        length.map(|v| v.to_str().unwrap().to_owned()),
    ));
    let mut body = req.into_body();
    let read = async move {
        while let Some(Ok(frame)) = body.frame().await {
            let data = frame.into_data().unwrap_or_default();
            seen.bytes.fetch_add(data.len() as u64, Ordering::SeqCst);
            let mut text = seen.text.lock().unwrap();
            text.extend_from_slice(&data);
            let drop = text.len().saturating_sub(4096);
            text.drain(..drop);
        }
    };
    let whole = |b: &'static str| Full::new(Bytes::from(b)).boxed();
    Ok(match does {
        Does::Reads => {
            read.await;
            Response::new(whole("ok"))
        }
        Does::Answers(status, location) => {
            let mut r = Response::builder().status(status);
            if let Some(l) = location {
                r = r.header("location", l);
            }
            r.body(whole("no")).unwrap()
        }
        Does::AnswersThenReads => {
            let (tx, rx) = tokio::sync::oneshot::channel();
            tokio::spawn(async move {
                read.await;
                let _ = tx.send(());
            });
            Response::new(
                StreamBody::new(futures::stream::once(async move {
                    let _ = rx.await;
                    Ok(hyper::body::Frame::data(Bytes::from("ok")))
                }))
                .boxed(),
            )
        }
        Does::ReadsAndHangs => {
            read.await;
            std::future::pending().await
        }
        Does::Hangs => std::future::pending().await,
    })
}

/// The host functions of an egress, called as the runtime's `fetch` does.
#[derive(Clone)]
struct Host {
    fns: Arc<HashMap<String, HostFn>>,
}

impl Host {
    fn new(cfg: EgressConfig) -> Self {
        Self {
            fns: Arc::new(Arc::new(Egress::new(cfg)).host_fns()),
        }
    }

    fn call(
        &self,
        name: &str,
        args: Value,
        bufs: Vec<Vec<u8>>,
    ) -> futures::future::BoxFuture<'static, Result<Value, String>> {
        use futures::FutureExt;
        let answer = self.fns[name](Message {
            json: args.to_string(),
            bufs,
        });
        async move { Ok(serde_json::from_str(&answer.await?.json).unwrap()) }.boxed()
    }

    /// `fetch_open` of a streamed request. It is under way when this returns.
    fn open(&self, method: &str, url: &str, extra: Value) -> Opened {
        let mut args = json!({"method": method, "url": url, "headers": [], "body": {"stream": true}, "requestId": "r"});
        args.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        tokio::spawn(self.call("fetch_open", args, vec![]))
    }

    async fn write(&self, chunk: Vec<u8>) -> bool {
        self.piece(chunk, false).await
    }

    async fn done(&self) -> bool {
        self.piece(vec![], true).await
    }

    async fn piece(&self, chunk: Vec<u8>, done: bool) -> bool {
        self.call(
            "fetch_write",
            json!({"requestId": "r", "done": done, "data": {"$buf": 0}}),
            vec![chunk],
        )
        .await
        .unwrap()["open"]
            .as_bool()
            .unwrap()
    }

    async fn abort(&self) {
        self.call("fetch_abort", json!({"requestId": "r"}), vec![])
            .await
            .unwrap();
    }
}

type Opened = tokio::task::JoinHandle<Result<Value, String>>;

async fn settled(open: Opened) -> Result<Value, String> {
    tokio::time::timeout(Duration::from_secs(20), open)
        .await
        .expect("the request ends")
        .unwrap()
}

fn kinds(audit: &RecordingSink) -> Vec<AuditKind> {
    let events = audit.events.lock().unwrap();
    events.iter().map(|e| e.kind.clone()).collect()
}

fn config(server: &Server) -> (EgressConfig, Arc<RecordingSink>) {
    let audit = Arc::new(RecordingSink::default());
    let cfg = EgressConfig::new(audit.clone(), granted_broker(&[&server.origin]));
    (cfg, audit)
}

/// The largest resident size of this process since [`reset_peak`], in bytes.
fn peak() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|l| l.starts_with("VmHWM")).unwrap();
    line.split_whitespace()
        .nth(1)
        .unwrap()
        .parse::<u64>()
        .unwrap()
        << 10
}

fn reset_peak() {
    std::fs::write("/proc/self/clear_refs", "5").unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_100_mb_body_is_sent_within_4_mib_of_memory() {
    let server = Server::start(&[("/up", Does::Reads)]).await;
    let (cfg, audit) = config(&server);
    let host = Host::new(cfg);
    let mut before = 0;
    let open = host.open("POST", &format!("{}/up", server.origin), json!({}));
    for i in 0..100 {
        assert!(host.write(vec![i as u8 + 1; MIB]).await, "chunk {i}");
        if i == 5 {
            // The connection's own buffers have their size by now.
            reset_peak();
            before = peak();
        }
    }
    assert!(host.done().await);
    assert_eq!(settled(open).await.unwrap()["status"], json!(200));
    assert_eq!(server.bytes(), 100 * MIB as u64);
    let grown = peak() - before;
    println!("grew by {} KiB", grown >> 10);
    assert!(grown < 4 * MIB as u64, "{grown}");
    // Its length is not known at the start.
    assert_eq!(server.requests()[0].2, None);
    assert!(kinds(&audit).iter().any(
        |k| matches!(k, AuditKind::Egress { bytes_out, status: Some(200), .. } if *bytes_out == 100 * MIB as u64)
    ));
}

/// A live call of a broker with no grants, so that its requests ask.
fn live_call(broker: &Broker) -> String {
    match broker.gate("t1", None, None, "fetch", &[], None).unwrap() {
        GateVerdict::Allow { lease } => lease,
        v => panic!("expected Allow, got {v:?}"),
    }
}

async fn card(broker: &Broker) -> ApprovalId {
    eventually("a card", || async {
        broker.pending().unwrap().first().map(|p| p.id.clone())
    })
    .await
}

#[tokio::test]
async fn nothing_is_taken_before_the_hop_is_allowed() {
    let server = Server::start(&[("/up", Does::Reads)]).await;
    for (say, taken) in [
        (ApprovalAnswer::Allow(GrantScope::Once), true),
        (ApprovalAnswer::Deny(GrantScope::Once), false),
    ] {
        let broker = granted_broker(&[]);
        let call = live_call(&broker);
        let audit = Arc::new(RecordingSink::default());
        let host = Host::new(EgressConfig::new(audit, broker.clone()));
        let open = host.open(
            "POST",
            &format!("{}/up", server.origin),
            json!({"call": call}),
        );
        // An empty chunk asks when the connection wants the first bytes.
        let mut first = Box::pin(host.write(vec![]));
        let id = tokio::select! {
            id = card(&broker) => id,
            _ = &mut first => panic!("taken while the card waits"),
        };
        assert!(futures::poll!(&mut first).is_pending());
        broker.answer(&id, say).unwrap();
        assert_eq!(first.await, taken);
        if taken {
            assert!(host.write(b"data".to_vec()).await);
            assert!(host.done().await);
            assert_eq!(settled(open).await.unwrap()["status"], json!(200));
        } else {
            let e = settled(open).await.unwrap_err();
            assert!(e.starts_with("CapabilityDenied"), "{e}");
            assert!(!host.write(b"late".to_vec()).await);
        }
    }
    assert_eq!(server.bytes(), 4);
}

#[tokio::test]
async fn a_slow_upload_outlives_the_header_timeout() {
    let server = Server::start(&[("/up", Does::Reads)]).await;
    let (mut cfg, _) = config(&server);
    cfg.header_timeout = Duration::from_millis(300);
    let host = Host::new(cfg);
    let open = host.open("POST", &format!("{}/up", server.origin), json!({}));
    let from = Instant::now();
    for _ in 0..20 {
        assert!(host.write(vec![1; 1000]).await);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // What the sender takes to make the next chunk is not the server's silence.
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(host.done().await);
    assert_eq!(settled(open).await.unwrap()["status"], json!(200));
    assert!(from.elapsed() > Duration::from_secs(2));
}

/// A server that reads `size` bytes a piece at a time, `every` so long, and answers at the end.
async fn slow_reader(size: usize, piece: usize, every: Duration) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    // Little of the body may wait in the kernel.
    socket.set_recv_buffer_size(16 << 10).unwrap();
    socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let listener = socket.listen(1).unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buf = vec![0; piece];
        // The head comes with the first piece.
        for _ in 0..size / piece {
            stream.read_exact(&mut buf).await.unwrap();
            tokio::time::sleep(every).await;
        }
        let _ = stream
            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n")
            .await;
        let _ = stream.read(&mut buf).await;
    });
    origin
}

#[tokio::test]
async fn a_slow_whole_body_outlives_the_header_timeout() {
    // 24 MiB, so that the kernel cannot hold it; read in at least 1.5 s.
    let origin = slow_reader(24 * MIB, 256 << 10, Duration::from_millis(15)).await;
    let mut cfg = EgressConfig::new(
        Arc::new(RecordingSink::default()),
        granted_broker(&[&origin]),
    );
    cfg.header_timeout = Duration::from_millis(700);
    let from = Instant::now();
    let args = json!({"method": "POST", "url": format!("{origin}/up"), "headers": [], "body": {"$buf": 0}});
    let head = Host::new(cfg)
        .call("fetch_open", args, vec![vec![1; 24 * MIB]])
        .await
        .unwrap();
    assert_eq!(head["status"], json!(200));
    assert!(from.elapsed() > Duration::from_millis(1400));
}

#[tokio::test]
async fn a_whole_body_keeps_its_length() {
    let server = Server::start(&[("/up", Does::Reads)]).await;
    let host = Host::new(config(&server).0);
    for size in [10, 3 * MIB] {
        let args = json!({"method": "POST", "url": format!("{}/up", server.origin), "headers": [], "body": {"$buf": 0}});
        host.call("fetch_open", args, vec![vec![1; size]])
            .await
            .unwrap();
        assert_eq!(server.requests().last().unwrap().2, Some(size.to_string()));
    }
    assert_eq!(server.bytes(), 3 * MIB as u64 + 10);
}

#[tokio::test]
async fn an_upload_that_stalls_times_out() {
    let server = Server::start(&[("/up", Does::Hangs)]).await;
    let (mut cfg, _) = config(&server);
    cfg.header_timeout = Duration::from_millis(300);
    let host = Host::new(cfg);
    let open = host.open("POST", &format!("{}/up", server.origin), json!({}));
    let mut sent = 0;
    while host.write(vec![1; MIB]).await {
        sent += 1;
        assert!(sent < 64, "the server reads nothing");
    }
    let e = settled(open).await.unwrap_err();
    assert!(e.contains("request body timed out"), "{e}");
}

#[tokio::test]
async fn silence_after_the_body_times_out() {
    let server = Server::start(&[("/up", Does::ReadsAndHangs)]).await;
    let (mut cfg, _) = config(&server);
    cfg.header_timeout = Duration::from_millis(300);
    let host = Host::new(cfg);
    let open = host.open("POST", &format!("{}/up", server.origin), json!({}));
    assert!(host.write(b"data".to_vec()).await);
    assert!(host.done().await);
    let from = Instant::now();
    let e = settled(open).await.unwrap_err();
    assert!(e.contains("response headers timed out"), "{e}");
    assert!(from.elapsed() > Duration::from_millis(200));
}

#[tokio::test]
async fn a_placeholder_across_two_chunks_ends_the_request() {
    let server = Server::start(&[("/up", Does::Reads)]).await;
    // Also spread over many chunks, and inside one.
    let one = b"xx pidroid-secret:github-token".to_vec();
    for split in [vec![9], (1..30).collect(), vec![]] {
        let (cfg, audit) = config(&server);
        let host = Host::new(cfg);
        let open = host.open("POST", &format!("{}/up", server.origin), json!({}));
        assert!(host.write(b"start".to_vec()).await);
        let mut at = 0;
        for to in split.into_iter().chain([one.len()]) {
            host.write(one[at..to].to_vec()).await;
            at = to;
        }
        assert!(!host.write(b"more".to_vec()).await);
        let e = settled(open).await.unwrap_err();
        assert!(e.starts_with("PlaceholderMisuse: pidroid-secret:"), "{e}");
        assert!(e.contains("may have acted"), "{e}");
        assert!(!server.text().contains("pidroid-secret:"));
        assert!(kinds(&audit)
            .iter()
            .any(|k| matches!(k, AuditKind::PlaceholderRefused { place, .. } if place == "body")));
    }
}

#[tokio::test]
async fn a_307_after_a_streamed_body_is_a_network_error() {
    let server = Server::start(&[
        ("/temp", Does::Answers(307, Some("/up"))),
        ("/found", Does::Answers(302, Some("/up"))),
        ("/see", Does::Answers(303, Some("/up"))),
        ("/up", Does::Reads),
    ])
    .await;
    let host = Host::new(config(&server).0);
    let send = |path: &'static str, extra: Value| {
        let (host, url) = (host.clone(), format!("{}{path}", server.origin));
        async move {
            let open = host.open("POST", &url, extra);
            host.write(b"data".to_vec()).await;
            host.done().await;
            settled(open).await
        }
    };
    // The standard's: a body with no source is sent once, and only a 303 drops it.
    for path in ["/temp", "/found"] {
        let e = send(path, json!({})).await.unwrap_err();
        assert!(e.starts_with("Network:") && e.contains("redirect"), "{e}");
    }
    assert_eq!(send("/see", json!({})).await.unwrap()["status"], json!(200));
    let last = server.requests().pop().unwrap();
    assert_eq!((last.0.as_str(), last.1.as_str()), ("GET", "/up"));
    // The caller that follows redirects itself gets it.
    let head = send("/temp", json!({"redirect": "manual"})).await.unwrap();
    assert_eq!(head["status"], json!(307));
}

#[tokio::test]
async fn the_budget_and_the_audit_count_streamed_bytes() {
    let server = Server::start(&[("/up", Does::Reads)]).await;
    let (mut cfg, audit) = config(&server);
    let dir = tempfile::tempdir().unwrap();
    let policy = PolicyStore::open(&dir.path().join("policy.db")).unwrap();
    let budget = ModelBudget::new(policy, Arc::new(pidroid_core::broker::SystemClock));
    budget.set_limits(BudgetLimits::default()).unwrap();
    cfg.budget = Some(budget.clone());
    // Its origin is metered, whichever path a request takes.
    cfg.model_routes = EgressRoutes::new(vec![ModelRoute {
        tool: false,
        provider: "p".into(),
        origin: server.origin.clone(),
        path_prefix: Some("/v1".into()),
        methods: None,
        local_network: false,
    }]);
    let host = Host::new(cfg);
    let open = host.open("POST", &format!("{}/up", server.origin), json!({}));
    for _ in 0..3 {
        assert!(host.write(vec![1; 100_000]).await);
    }
    assert!(host.done().await);
    settled(open).await.unwrap();
    assert_eq!(budget.status().bytes, 300_000);
    assert_eq!(budget.status().requests, 1);
    assert!(kinds(&audit).iter().any(|k| matches!(
        k,
        AuditKind::Egress {
            bytes_out: 300_000,
            ..
        }
    )));
}

#[tokio::test]
async fn an_answer_before_the_body_ends_stops_the_upload() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let closed = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut head = [0; 1024];
        let _ = stream.read(&mut head).await.unwrap();
        stream
            .write_all(b"HTTP/1.1 401 Unauthorized\r\ncontent-length: 2\r\n\r\n")
            .await
            .unwrap();
        // The rest of the answer comes while the client has long stopped sending.
        tokio::time::sleep(Duration::from_millis(300)).await;
        stream.write_all(b"no").await.unwrap();
        while stream.read(&mut head).await.is_ok_and(|n| n > 0) {}
    });
    let audit = Arc::new(RecordingSink::default());
    let host = Host::new(EgressConfig::new(audit, granted_broker(&[&origin])));
    let open = host.open("POST", &format!("{origin}/up"), json!({}));
    let mut sent = 0;
    while host.write(vec![1; MIB]).await {
        sent += 1;
        assert!(sent < 64, "the upload goes on");
    }
    let head = settled(open).await.unwrap();
    assert_eq!(head["status"], json!(401));
    // Its body can still be read, and the connection goes after that.
    for done in [false, true] {
        let read = host
            .call("fetch_read", json!({"id": head["id"]}), vec![])
            .await
            .unwrap();
        assert_eq!(read["done"], json!(done));
    }
    tokio::time::timeout(Duration::from_secs(10), closed)
        .await
        .expect("the connection is closed")
        .unwrap();
}

/// `git http-backend` sends the head of its answer before it reads the pack.
#[tokio::test]
async fn an_early_200_does_not_stop_the_upload() {
    let server = Server::start(&[("/up", Does::AnswersThenReads)]).await;
    let host = Host::new(config(&server).0);
    let open = host.open("POST", &format!("{}/up", server.origin), json!({}));
    for _ in 0..20 {
        assert!(host.write(vec![1; MIB]).await);
    }
    assert!(!open.is_finished(), "the answer comes after the body");
    assert!(host.done().await);
    let head = settled(open).await.unwrap();
    assert_eq!(head["status"], json!(200));
    let read = host
        .call("fetch_read", json!({"id": head["id"]}), vec![])
        .await
        .unwrap();
    assert_eq!(read["done"], json!(false));
    assert_eq!(server.bytes(), 20 * MIB as u64);
}

#[tokio::test]
async fn an_abort_or_a_runtime_that_ends_stops_the_upload() {
    let server = Server::start(&[("/up", Does::Reads)]).await;
    let host = Host::new(config(&server).0);
    let open = host.open("POST", &format!("{}/up", server.origin), json!({}));
    assert!(host.write(b"data".to_vec()).await);
    host.abort().await;
    assert!(settled(open).await.unwrap_err().starts_with("Aborted"));
    assert!(!host.write(b"more".to_vec()).await);

    // The runtime's calls are dropped with it: nobody will send the rest.
    let (cfg, audit) = config(&server);
    let host = Host::new(cfg);
    let open = host.open("POST", &format!("{}/up", server.origin), json!({}));
    assert!(host.write(b"data".to_vec()).await);
    open.abort();
    let _ = open.await;
    eventually("the request's end", || async {
        kinds(&audit)
            .iter()
            .any(|k| matches!(k, AuditKind::Egress { status: None, .. }))
            .then_some(())
    })
    .await;
}

#[tokio::test]
async fn fetch_write_refuses_what_it_cannot_send() {
    let server = Server::start(&[("/up", Does::Reads)]).await;
    let host = Host::new(config(&server).0);
    let args = json!({"requestId": "r", "done": false, "data": {"$buf": 0}});
    let e = host
        .call("fetch_write", args, vec![vec![0; MIB + 1]])
        .await
        .unwrap_err();
    assert!(e.contains("1048576"), "{e}");
    for junk in [
        json!(null),
        json!({}),
        json!({"requestId": 1, "done": false}),
        json!({"requestId": "r", "done": false, "data": {"$buf": 7}}),
    ] {
        host.call("fetch_write", junk, vec![]).await.unwrap_err();
    }
    // A stream has to be named to be written to.
    let e = settled(host.open(
        "POST",
        &format!("{}/up", server.origin),
        json!({"requestId": null}),
    ))
    .await
    .unwrap_err();
    assert!(e.contains("requestId"), "{e}");
}

/// The whole way: a stream in the runtime, `fetch`, the network.
#[tokio::test(flavor = "multi_thread")]
async fn a_javascript_stream_of_100_mb_is_sent() {
    let server = Server::start(&[("/up", Does::Reads)]).await;
    let host = Arc::new(Egress::new(config(&server).0)).host_fns();
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), host).unwrap();
    let src = format!(
        r#"export async function f() {{
          let n = 0;
          const body = new ReadableStream({{ pull(c) {{ if (n++ === 100) c.close(); else c.enqueue(new Uint8Array(1 << 20).fill(n)); }} }});
          const r = await fetch("{}/up", {{ method: "POST", body, duplex: "half" }});
          return [r.status, await r.text()];
        }}"#,
        server.origin
    );
    rt.load_module("t", src).await.unwrap();
    let out = rt.call("t", "f", "[]".into()).await.unwrap();
    assert_eq!(out.json, r#"[200,"ok"]"#);
    assert_eq!(server.bytes(), 100 * MIB as u64);
}
