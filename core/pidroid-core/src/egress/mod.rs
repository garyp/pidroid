//! Allowlist-backed HTTP egress for the agent runtime's `fetch`.
//!
//! Rust is the only security boundary: JS hands over a request, and Rust checks the origin
//! against the allowlist, applies the secret placeholder rule ([`secrets`]), follows redirects
//! itself (re-checking both on every hop) and streams the body back. Secret values never
//! enter JS: every string returned (URL, headers, error messages) is scrubbed of them.
//!
//! Host functions (see [`Egress::host_fns`]):
//!
//! | Function | Arguments | Result |
//! |---|---|---|
//! | `fetch_open` | `{method, url, headers: [[name, value]], body: {$b64} \| null}` | `{id, status, statusText, url, headers: [[name, value]]}` |
//! | `fetch_read` | `{id}` | `{done, chunk: {$b64} \| null}` |
//! | `fetch_abort` | `{id}` | `{}` |
//!
//! All network I/O runs on the egress's own tokio runtime thread, so connections and the
//! pool do not depend on (or stall) the JS actor's runtime.

mod secrets;

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::FutureExt;
use reqwest::header::{HeaderName, HeaderValue, LOCATION};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use tokio::sync::{oneshot, watch};
use url::Url;

pub use secrets::{
    check_and_substitute, PreparedHeader, PreparedRequest, SecretBinding, PLACEHOLDER_MARKER,
};

use crate::boundary;
use crate::runtime::HostFn;

/// Most redirects followed for one `fetch`.
const MAX_REDIRECTS: usize = 10;
/// Replaces a secret value in any string headed for JS.
const REDACTED: &str = "[redacted]";
/// Request headers Rust controls itself; JS-supplied ones are dropped (fetch's forbidden
/// request headers that matter for the wire format and routing). `accept-encoding` is among
/// them because the client does not decompress, so JS must never ask for an encoding.
const FORBIDDEN_REQUEST_HEADERS: &[&str] = &[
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
    #[error("PlaceholderMisuse: {0}")]
    PlaceholderMisuse(String),
    #[error("Network: {0}")]
    Network(String),
    #[error("BadHandle: {0}")]
    BadHandle(String),
    #[error("Aborted: {0}")]
    Aborted(String),
}

pub struct EgressConfig {
    /// Origins `fetch` may reach, as `scheme://host[:port]` (normalised here: default ports
    /// dropped, host lower-cased). Only `http` and `https` are supported.
    pub allowed_origins: Vec<String>,
    /// Secret bindings and their values.
    pub bindings: Vec<(SecretBinding, String /*secret value*/)>,
    /// Test-only: real origin -> mock origin, applied at connect time after every policy
    /// check. Ignored (with an error log) unless built with the `test-hooks` feature.
    pub origin_rewrites: Vec<(String, String)>,
}

/// `scheme://host[:port]` of an `http`/`https` URL (default port dropped), else `None`.
pub(crate) fn origin_of(url: &Url) -> Option<String> {
    matches!(url.scheme(), "http" | "https").then(|| url.origin().ascii_serialization())
}

/// The checked, immutable policy plus the client and open bodies.
struct Inner {
    allowed: HashSet<String>,
    bindings: Vec<(SecretBinding, String)>,
    rewrites: HashMap<String, Url>,
    /// Non-empty secret values (raw and JSON-escaped), scrubbed from the URL, headers and
    /// error messages returned to JS.
    secrets: Vec<String>,
    client: reqwest::Client,
    bodies: Mutex<HashMap<u64, Arc<OpenBody>>>,
    next_id: AtomicU64,
}

/// A response body JS reads with `fetch_read`.
struct OpenBody {
    resp: tokio::sync::Mutex<Option<reqwest::Response>>,
    /// Set to `true` by `fetch_abort`; cancels a read in progress.
    cancel: watch::Sender<bool>,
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
    /// Builds the client (ring + webpki roots, no proxy, no automatic redirects) and starts
    /// the I/O thread.
    ///
    /// # Panics
    /// If the I/O thread or its runtime cannot be started, or the client cannot be built.
    pub fn new(cfg: EgressConfig) -> Self {
        // Ignore the error: a provider may already be installed (by an earlier Egress).
        let _ = rustls::crypto::ring::default_provider().install_default();

        let roots = rustls::RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        let mut tls = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .expect("ring supports the default TLS versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
        tls.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];

        // `tls_backend_preconfigured` is what the deprecated `use_preconfigured_tls` calls.
        let client = reqwest::Client::builder()
            .tls_backend_preconfigured(tls)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .connect_timeout(Duration::from_secs(30))
            .build()
            .expect("egress HTTP client");

        let allowed = cfg
            .allowed_origins
            .iter()
            .filter_map(|o| {
                let n = secrets::normalize_origin(o);
                if n.is_none() {
                    log::error!(target: "pidroid::egress", "ignoring invalid allowed origin {o:?}");
                }
                n
            })
            .collect();
        // Each secret as is and as it appears inside a JSON string.
        let secrets = cfg
            .bindings
            .iter()
            .filter(|(_, v)| !v.is_empty())
            .flat_map(|(_, v)| {
                let quoted = serde_json::to_string(v).unwrap_or_default();
                [v.clone(), quoted[1..quoted.len() - 1].to_string()]
            })
            .collect::<HashSet<String>>()
            .into_iter()
            .collect();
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
                allowed,
                bindings: cfg.bindings,
                rewrites,
                secrets,
                client,
                bodies: Mutex::new(HashMap::new()),
                next_id: AtomicU64::new(1),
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

    /// `fetch_open`, `fetch_read` and `fetch_abort`.
    pub fn host_fns(self: Arc<Self>) -> HashMap<String, HostFn> {
        let mut m: HashMap<String, HostFn> = HashMap::new();
        m.insert("fetch_open".into(), self.host_fn(Inner::open));
        m.insert("fetch_read".into(), self.host_fn(Inner::read));
        m.insert("fetch_abort".into(), self.host_fn(Inner::abort));
        m
    }

    fn host_fn<F, Fut>(self: &Arc<Self>, op: F) -> HostFn
    where
        F: Fn(Arc<Inner>, Value) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Value, EgressError>> + Send + 'static,
    {
        let egress = self.clone();
        let op = Arc::new(op);
        Arc::new(move |json: String| {
            let inner = egress.inner.clone();
            let op = op.clone();
            let task = egress.io.spawn(async move {
                let args: Value = serde_json::from_str(&json)
                    .map_err(|e| EgressError::Network(format!("bad host-call arguments: {e}")))?;
                op(inner, args).await
            });
            let scrub = egress.inner.clone();
            // The result resolves a host promise, which starts a new CPU slice before JS
            // resumes (see `runtime::quickjs::host_function`).
            async move {
                let res = match task.await {
                    Ok(r) => r,
                    Err(e) => Err(EgressError::Network(format!("egress task failed: {e}"))),
                };
                // `fetch_open` scrubs its own strings; chunks are body bytes and pass as is.
                res.map(|v| v.to_string())
                    .map_err(|e| scrub.redact(&e.to_string()))
            }
            .boxed()
        })
    }
}

/// Normalises test-only origin rewrites; ignores them outside `test-hooks` builds.
fn rewrites(list: Vec<(String, String)>) -> HashMap<String, Url> {
    if !cfg!(feature = "test-hooks") {
        if !list.is_empty() {
            log::error!(target: "pidroid::egress", "origin rewrites need the test-hooks feature; ignoring them");
        }
        return HashMap::new();
    }
    list.into_iter()
        .filter_map(|(from, to)| {
            let from = secrets::normalize_origin(&from)?;
            let to = Url::parse(&secrets::normalize_origin(&to)?).ok()?;
            Some((from, to))
        })
        .collect()
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, EgressError> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| EgressError::Network(format!("bad host-call arguments: missing {key}")))
}

fn id_arg(args: &Value) -> Result<u64, EgressError> {
    args.get("id")
        .and_then(Value::as_u64)
        .ok_or_else(|| EgressError::BadHandle("missing fetch id".into()))
}

/// Latin-1 view of header bytes, as `fetch` exposes byte strings.
fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| b as char).collect()
}

/// A reqwest error and its causes, without the URL (it may be a rewritten mock origin).
fn network(e: reqwest::Error) -> EgressError {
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

impl Inner {
    /// Replaces every secret value in `s`.
    fn redact(&self, s: &str) -> String {
        let mut out = s.to_string();
        for secret in &self.secrets {
            if out.contains(secret.as_str()) {
                out = out.replace(secret.as_str(), REDACTED);
            }
        }
        out
    }

    /// Origin check for one hop.
    fn check_origin(&self, url: &Url) -> Result<String, EgressError> {
        match origin_of(url) {
            Some(o) if self.allowed.contains(&o) => Ok(o),
            Some(o) => Err(EgressError::OriginNotAllowed(o)),
            None => Err(EgressError::OriginNotAllowed(format!(
                "unsupported scheme {}",
                url.scheme()
            ))),
        }
    }

    /// The URL actually connected to: `url` with a test-only origin rewrite applied.
    fn connect_url(&self, url: &Url, origin: &str) -> Url {
        let Some(to) = self.rewrites.get(origin) else {
            return url.clone();
        };
        let mut out = to.clone();
        out.set_path(url.path());
        out.set_query(url.query());
        out
    }

    async fn open(self: Arc<Self>, args: Value) -> Result<Value, EgressError> {
        let method = args.get("method").and_then(Value::as_str).unwrap_or("GET");
        let url = Url::parse(str_arg(&args, "url")?)
            .map_err(|e| EgressError::Network(format!("invalid URL: {e}")))?;
        let mut headers = Vec::new();
        for pair in args
            .get("headers")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            match pair.as_array().map(Vec::as_slice) {
                Some([Value::String(n), Value::String(v)]) => {
                    headers.push(PreparedHeader::new(n.clone(), v.clone()))
                }
                _ => return Err(EgressError::Network("bad header pair".into())),
            }
        }
        let body = match args.get("body") {
            None | Some(Value::Null) => None,
            Some(v) => Some(
                boundary::decode_bytes(v)
                    .ok_or_else(|| EgressError::Network("bad request body".into()))?,
            ),
        };
        let mut req = PreparedRequest {
            method: method.to_string(),
            url,
            headers,
            body,
        };

        let mut origin = self.check_origin(&req.url)?;
        check_and_substitute(&mut req, &self.bindings)?;
        req.headers.retain(|h| {
            !FORBIDDEN_REQUEST_HEADERS
                .iter()
                .any(|f| h.name.eq_ignore_ascii_case(f))
        });

        let mut redirects = 0;
        let resp = loop {
            let resp = self.send(&req, &origin).await?;
            let status = resp.status();
            let location = resp.headers().get(LOCATION).cloned();
            let Some(location) = location.filter(|_| status.is_redirection()) else {
                break resp;
            };
            if !matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308) {
                break resp;
            }
            drop(resp);
            if redirects == MAX_REDIRECTS {
                return Err(EgressError::Network(format!(
                    "more than {MAX_REDIRECTS} redirects"
                )));
            }
            redirects += 1;
            let location = location
                .to_str()
                .map_err(|_| EgressError::Network("redirect location is not ASCII".into()))?;
            let next = req
                .url
                .join(location)
                .map_err(|e| EgressError::Network(format!("bad redirect location: {e}")))?;
            origin = self.redirect_hop(&mut req, status, next)?;
        };

        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let status = resp.status();
        // A server may echo a secret back; JS must not see it.
        let headers: Vec<Value> = resp
            .headers()
            .iter()
            .map(|(k, v)| json!([k.as_str(), self.redact(&latin1(v.as_bytes()))]))
            .collect();
        let result = json!({
            "id": id,
            "status": status.as_u16(),
            "statusText": status.canonical_reason().unwrap_or(""),
            "url": self.redact(req.url.as_str()),
            "headers": headers,
        });
        let (cancel, _) = watch::channel(false);
        self.bodies.lock().unwrap().insert(
            id,
            Arc::new(OpenBody {
                resp: tokio::sync::Mutex::new(Some(resp)),
                cancel,
            }),
        );
        Ok(result)
    }

    /// Moves `req` to the redirect target `next`: rewrites the method and body as `fetch`
    /// does, re-checks the allowlist, strips substituted secrets not bound to the new origin
    /// and re-scans for placeholders. Returns the new origin.
    fn redirect_hop(
        &self,
        req: &mut PreparedRequest,
        status: StatusCode,
        next: Url,
    ) -> Result<String, EgressError> {
        let to_get = match status.as_u16() {
            303 => req.method != "HEAD",
            301 | 302 => req.method == "POST",
            _ => false,
        };
        if to_get {
            req.method = "GET".into();
            req.body = None;
            req.headers
                .retain(|h| !BODY_HEADERS.iter().any(|b| h.name.eq_ignore_ascii_case(b)));
        }
        req.url = next;
        let origin = self.check_origin(&req.url)?;
        req.headers.retain(|h| match &h.secret_origins {
            Some(origins) => origins.contains(&origin),
            None => true,
        });
        check_and_substitute(req, &self.bindings)?;
        Ok(origin)
    }

    /// Sends one hop. Only reached after the origin and placeholder checks for this hop.
    async fn send(
        &self,
        req: &PreparedRequest,
        origin: &str,
    ) -> Result<reqwest::Response, EgressError> {
        let method = Method::from_bytes(req.method.as_bytes())
            .map_err(|_| EgressError::Network(format!("invalid method {:?}", req.method)))?;
        let mut rb = self
            .client
            .request(method, self.connect_url(&req.url, origin));
        for h in &req.headers {
            let name = HeaderName::from_bytes(h.name.as_bytes())
                .map_err(|_| EgressError::Network(format!("invalid header name {:?}", h.name)))?;
            // Never echo the value: it may hold a secret.
            let mut value = HeaderValue::from_str(&h.value)
                .map_err(|_| EgressError::Network(format!("invalid value for header {name}")))?;
            value.set_sensitive(h.secret_origins.is_some());
            rb = rb.header(name, value);
        }
        if let Some(body) = &req.body {
            rb = rb.body(body.clone());
        }
        rb.send().await.map_err(network)
    }

    async fn read(self: Arc<Self>, args: Value) -> Result<Value, EgressError> {
        let id = id_arg(&args)?;
        let body = self
            .bodies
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
                Ok(json!({"done": false, "chunk": boundary::encode_bytes(&chunk)}))
            }
            Got::Chunk(Ok(None)) => {
                *resp = None;
                self.bodies.lock().unwrap().remove(&id);
                Ok(json!({"done": true, "chunk": null}))
            }
            Got::Chunk(Err(e)) => {
                *resp = None;
                self.bodies.lock().unwrap().remove(&id);
                Err(network(e))
            }
            Got::Cancelled => {
                *resp = None;
                Err(EgressError::Aborted(format!("fetch body {id} was aborted")))
            }
        }
    }

    async fn abort(self: Arc<Self>, args: Value) -> Result<Value, EgressError> {
        let id = id_arg(&args)?;
        let body = self.bodies.lock().unwrap().remove(&id);
        if let Some(body) = body {
            body.cancel.send_replace(true);
            // Drop the connection now unless a read holds it; that read drops it on cancel.
            if let Ok(mut resp) = body.resp.try_lock() {
                *resp = None;
            }
        }
        Ok(json!({}))
    }
}
