//! A scripted npm registry: each path answers one fixed way, and every request is recorded.
use bytes::Bytes;
use hyper::body::Incoming;
use hyper::header::{
    HeaderValue, CONTENT_LENGTH, CONTENT_RANGE, LAST_MODIFIED, LOCATION, RANGE,
};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use std::collections::HashMap;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, Notify};
use tokio::task::JoinSet;

use crate::ChanBody;

/// The size of each piece a body is sent in.
const CHUNK: usize = 64 * 1024;

/// How a path is answered. Every other path is a 404.
#[derive(Clone, Debug)]
pub enum Served {
    Ok(Vec<u8>),
    Status(u16),
    /// `body` as a file of its own date: a request with a `Range` header gets a 206 with `body`'s first byte and
    /// its length, any other the whole.
    Ranged {
        body: Vec<u8>,
        last_modified: String,
    },
    /// A request with a `Range` header gets a 206 saying the file has this many bytes; any other a 404.
    SizedOnly(usize),
    /// No answer at all.
    Silent,
    /// A 302 to this location.
    Redirect(String),
    /// `body`, once the test releases `gate` ([`tokio::sync::Notify::notify_one`]); a request with a `Range`
    /// header gets it at once.
    Held {
        gate: Arc<Notify>,
        body: Vec<u8>,
    },
    /// The head promises `body`, its first `send` bytes follow, then nothing more.
    Stall {
        send: usize,
        body: Vec<u8>,
    },
    /// `body` in pieces of `piece` bytes, `pause` apart.
    Drip {
        piece: usize,
        pause: Duration,
        body: Vec<u8>,
    },
}

struct Shared {
    files: HashMap<String, Served>,
    requests: Mutex<Vec<String>>,
    given_up: AtomicUsize,
}

pub struct MockRegistry {
    addr: SocketAddr,
    shared: Arc<Shared>,
    accept: tokio::task::AbortHandle,
}

impl MockRegistry {
    pub async fn start(files: Vec<(String, Served)>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local_addr");
        let shared = Arc::new(Shared {
            files: files.into_iter().collect(),
            requests: Mutex::new(Vec::new()),
            given_up: AtomicUsize::new(0),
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

    /// The path of every request so far.
    pub fn requests(&self) -> Vec<String> {
        self.shared.requests.lock().unwrap().clone()
    }

    /// How many requests for a [`Served::Silent`] path the client has since closed.
    pub fn given_up(&self) -> usize {
        self.shared.given_up.load(Ordering::SeqCst)
    }
}

impl Drop for MockRegistry {
    fn drop(&mut self) {
        self.accept.abort();
    }
}

async fn handle(sh: Arc<Shared>, req: Request<Incoming>) -> Result<Response<ChanBody>, Infallible> {
    let path = req.uri().path().to_string();
    sh.requests.lock().unwrap().push(path.clone());
    let ranged = req.headers().contains_key(RANGE);
    let (tx, rx) = mpsc::channel::<Bytes>(4);
    let mut resp = Response::new(ChanBody(rx));
    let (body, send, piece, pause, stall) = match sh.files.get(&path).cloned() {
        None => return Ok(with_status(resp, 404)),
        Some(Served::Status(status)) => return Ok(with_status(resp, status)),
        Some(Served::SizedOnly(_)) if !ranged => return Ok(with_status(resp, 404)),
        Some(Served::SizedOnly(length)) => {
            let of = format!("bytes 0-0/{length}");
            resp.headers_mut().insert(
                CONTENT_RANGE,
                HeaderValue::from_str(&of).expect("valid range"),
            );
            *resp.status_mut() = StatusCode::PARTIAL_CONTENT;
            (vec![0], 1, CHUNK, Duration::ZERO, false)
        }
        Some(Served::Ranged {
            mut body,
            last_modified,
        }) => {
            let headers = resp.headers_mut();
            headers.insert(
                LAST_MODIFIED,
                HeaderValue::from_str(&last_modified).expect("valid date"),
            );
            if ranged && !body.is_empty() {
                let of = format!("bytes 0-0/{}", body.len());
                headers.insert(
                    CONTENT_RANGE,
                    HeaderValue::from_str(&of).expect("valid range"),
                );
                *resp.status_mut() = StatusCode::PARTIAL_CONTENT;
                body.truncate(1);
            }
            let send = body.len();
            (body, send, CHUNK, Duration::ZERO, false)
        }
        Some(Served::Silent) => {
            // The server drops this future when the client closes the connection.
            let _closed = OnDrop(|| {
                sh.given_up.fetch_add(1, Ordering::SeqCst);
            });
            return std::future::pending().await;
        }
        Some(Served::Redirect(to)) => {
            resp.headers_mut().insert(
                LOCATION,
                HeaderValue::from_str(&to).expect("valid location"),
            );
            return Ok(with_status(resp, 302));
        }
        Some(Served::Ok(body)) => {
            let send = body.len();
            (body, send, CHUNK, Duration::ZERO, false)
        }
        Some(Served::Held { gate, body }) => {
            if !ranged {
                gate.notified().await;
            }
            let send = body.len();
            (body, send, CHUNK, Duration::ZERO, false)
        }
        Some(Served::Stall { send, body }) => (body, send, CHUNK, Duration::ZERO, true),
        Some(Served::Drip { piece, pause, body }) => {
            let send = body.len();
            (body, send, piece, pause, false)
        }
    };
    resp.headers_mut()
        .insert(CONTENT_LENGTH, HeaderValue::from(body.len()));
    tokio::spawn(async move {
        for chunk in body[..send].chunks(piece) {
            tokio::time::sleep(pause).await;
            if tx.send(Bytes::copy_from_slice(chunk)).await.is_err() {
                return;
            }
        }
        if stall {
            tx.closed().await;
        }
    });
    Ok(resp)
}

/// Runs its function when it is dropped.
struct OnDrop<F: FnMut()>(F);

impl<F: FnMut()> Drop for OnDrop<F> {
    fn drop(&mut self) {
        (self.0)()
    }
}

/// `resp` with `status` and an empty body.
fn with_status(mut resp: Response<ChanBody>, status: u16) -> Response<ChanBody> {
    *resp.status_mut() = StatusCode::from_u16(status).expect("valid status");
    resp.headers_mut()
        .insert(CONTENT_LENGTH, HeaderValue::from(0));
    resp
}
