use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::approval_policy::{ApprovalScope, ApprovalStore};

/// Max response body buffered before truncation (sandbox cap; the WHATWG spec
/// imposes no such limit).
const NET_FETCH_BODY_CAP_BYTES: usize = 10 * 1024 * 1024;
/// WHATWG fetch redirect limit.
const MAX_REDIRECTS: usize = 20;

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct NetFetchMeta {
    pub url: String,
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default)]
    pub has_body: bool,
    /// WHATWG `RequestRedirect`: `"follow"` (default) | `"manual"` | `"error"`.
    /// Absent → `"follow"`, so `web_fetch` (which never sets it) keeps following.
    #[serde(default)]
    pub redirect: Option<String>,
    /// WHATWG `RequestMode` (`"cors"` | `"no-cors"` | `"same-origin"` |
    /// `"navigate"`). RECORDED ONLY (deserialized for wire completeness) — a
    /// native (non-browser) reqwest transport has no same-origin/CORS concept,
    /// so this is a deliberate no-op; see the rationale comment in
    /// `fetch_with_approval`. `#[allow(dead_code)]`: intentionally never read.
    #[serde(default)]
    #[allow(dead_code)]
    pub mode: Option<String>,
    /// WHATWG `RequestCredentials` (`"omit"` | `"same-origin"` | `"include"`).
    /// RECORDED ONLY — reqwest here has no cookie jar and we never attach
    /// ambient credentials, so this is a deliberate no-op; see
    /// `fetch_with_approval`. `#[allow(dead_code)]`: intentionally never read.
    #[serde(default)]
    #[allow(dead_code)]
    pub credentials: Option<String>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct NetFetchResponseMeta {
    pub status: u16,
    pub status_text: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub truncated: bool,
    /// Filtered-response type: `"basic"` normally, `"opaqueredirect"` when the
    /// request used `redirect: "manual"` and a redirect was encountered.
    pub response_type: String,
}

/// WHATWG origin serialization; rejects non-http(s) schemes (→ guest TypeError).
fn origin_of(url: &url::Url) -> Result<String, String> {
    match url.scheme() {
        "http" | "https" => Ok(url.origin().ascii_serialization()),
        other => Err(format!(
            "unsupported scheme '{other}': only http and https are allowed"
        )),
    }
}

#[tauri::command]
pub async fn net_fetch(
    store: State<'_, ApprovalStore>,
    request: tauri::ipc::Request<'_>,
) -> Result<tauri::ipc::Response, String> {
    // Raw on desktop; a JSON byte array on Android — see invoke_body_bytes.
    let raw = crate::binary_envelope::invoke_body_bytes(request.body())
        .map_err(|e| format!("net_fetch: {e}"))?;
    let (meta_json, payload) = crate::binary_envelope::decode_envelope(&raw)?;
    let req: NetFetchMeta =
        serde_json::from_str(&meta_json).map_err(|e| format!("net_fetch meta: {e}"))?;
    let body: Option<Vec<u8>> = req.has_body.then(|| payload.to_vec());

    // Shared approval + redirect + request-build; returns the final response.
    let outcome = fetch_with_approval(&store, &req, body).await?;

    // Buffer the body under the sandbox size cap, marking `truncated` past it.
    // An opaque-redirect outcome (`redirect: "manual"`) carries no response to
    // drain, so the body stays empty.
    let mut buf: Vec<u8> = Vec::new();
    let mut truncated = false;
    if let Some(resp) = outcome.resp {
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| e.to_string())?;
            let remaining = NET_FETCH_BODY_CAP_BYTES - buf.len();
            if chunk.len() > remaining {
                buf.extend_from_slice(&chunk[..remaining]);
                truncated = true;
                break;
            }
            buf.extend_from_slice(&chunk);
        }
    }

    let meta = NetFetchResponseMeta {
        status: outcome.status,
        status_text: outcome.status_text,
        url: outcome.final_url,
        headers: outcome.headers,
        truncated,
        response_type: outcome.response_type,
    };
    let meta_json = serde_json::to_string(&meta).map_err(|e| e.to_string())?;
    Ok(tauri::ipc::Response::new(
        crate::binary_envelope::encode_envelope(&meta_json, &buf),
    ))
}

// -----------------------------------------------------------------------------
// Phase 2C: pull-based streaming (net_fetch_open / net_fetch_read / net_fetch_abort)
// -----------------------------------------------------------------------------

use bytes::Bytes;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Bound on the in-flight read-ahead bytes buffered in Rust per stream. A slow
/// guest backpressures the *server* at this ceiling rather than letting Rust
/// buffer an unbounded download. NOTE: streaming has **no** total-size cap
/// (unlike buffered `net_fetch`'s `NET_FETCH_BODY_CAP_BYTES`); only the
/// in-flight read-ahead buffer is bounded.
const STREAM_READAHEAD_CAP_BYTES: usize = 1024 * 1024;
/// Default coalescing target for a single `net_fetch_read` when the caller omits
/// `maxBytes`. Whole chunks are returned, so a single chunk larger than this may
/// exceed it — this bounds *coalescing*, not the minimum unit.
const STREAM_READ_COALESCE_BYTES: usize = 256 * 1024;
/// Max time a single `net_fetch_read` waits for the next byte before returning an
/// `Err`. A stalled server must never hang a read forever.
const STREAM_READ_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct NetFetchReadMeta {
    pub stream_id: u64,
    #[serde(default)]
    pub max_bytes: Option<usize>,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct NetFetchAbortMeta {
    pub stream_id: u64,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct NetFetchOpenMeta {
    pub stream_id: u64,
    pub status: u16,
    pub status_text: String,
    pub url: String,
    pub redirected: bool,
    pub response_type: String,
    pub headers: Vec<(String, String)>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct NetFetchReadResponseMeta {
    pub done: bool,
}

/// The final response of the shared approval+redirect loop, plus the response
/// metadata both the buffered and streaming paths need.
#[derive(Debug)]
struct FetchOutcome {
    /// The final response, body not yet drained. `None` for an opaque-redirect
    /// outcome (`redirect: "manual"` hit a redirect): per the fetch spec an
    /// opaque-redirect filtered response has NO readable body, so both paths
    /// yield an empty body rather than reading the redirect response.
    resp: Option<reqwest::Response>,
    status: u16,
    status_text: String,
    final_url: String,
    headers: Vec<(String, String)>,
    /// True when at least one redirect hop was followed.
    redirected: bool,
    /// Filtered-response type: `"basic"` normally, `"opaqueredirect"` for a
    /// manual-mode redirect.
    response_type: String,
}

/// The opaque-redirect filtered response produced by `redirect: "manual"` when a
/// redirect is encountered: status 0, no headers, no body, `redirected: false`,
/// empty final URL (the redirect target is deliberately not exposed to the
/// guest). See <https://fetch.spec.whatwg.org/#concept-filtered-response-opaque-redirect>.
fn opaque_redirect_outcome() -> FetchOutcome {
    FetchOutcome {
        resp: None,
        status: 0,
        status_text: String::new(),
        final_url: String::new(),
        headers: Vec::new(),
        redirected: false,
        response_type: "opaqueredirect".to_string(),
    }
}

/// How the next hop of a followed redirect is rewritten, per the fetch spec's
/// "HTTP-redirect fetch" algorithm. Pure and unit-tested.
#[derive(Debug, PartialEq)]
struct RedirectPlan {
    /// The method for the next request (POST→GET on 301/302/303; 303 also
    /// rewrites non-HEAD methods; 307/308 preserve the method).
    method: reqwest::Method,
    /// When the method was rewritten to GET, the body is dropped and the
    /// body-describing request headers are stripped.
    drop_body: bool,
    /// The hop crosses to a different origin — strip `Authorization`/`Cookie`.
    cross_origin: bool,
}

/// Compute the redirect rewrite for a followed hop. `status` is the 3xx code,
/// `method` the current request method, `cross_origin` whether the redirect
/// target's origin differs from the current origin.
fn plan_redirect(status: u16, method: &reqwest::Method, cross_origin: bool) -> RedirectPlan {
    let mut new_method = method.clone();
    let mut drop_body = false;
    // 301/302: only POST is rewritten to GET (other methods, incl. bodies on
    // e.g. PUT, are preserved). 303: every method except HEAD becomes GET.
    // 307/308: method AND body are preserved unchanged.
    if (status == 301 || status == 302) && *method == reqwest::Method::POST {
        new_method = reqwest::Method::GET;
        drop_body = true;
    } else if status == 303 && *method != reqwest::Method::HEAD {
        new_method = reqwest::Method::GET;
        drop_body = true;
    }
    RedirectPlan {
        method: new_method,
        drop_body,
        cross_origin,
    }
}

/// Case-insensitively drop `k` from a header list.
fn remove_header(headers: &mut Vec<(String, String)>, name: &str) {
    headers.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
}

/// One coalesced slice handed back to the guest by `net_fetch_read`.
#[derive(Debug)]
struct ReadChunk {
    done: bool,
    payload: Vec<u8>,
}

/// Per-stream read-ahead state. The outer `StreamRegistry` map is locked only to
/// insert/look-up/remove an `Arc<StreamEntry>`; all `await`ing on `rx` happens
/// against the cloned `Arc`, never while the outer map lock is held.
struct StreamEntry {
    /// The read-ahead producer's chunks (or a terminal stream error). Guarded by
    /// an async mutex so a single reader holds it across `recv().await`.
    rx: tokio::sync::Mutex<tokio::sync::mpsc::UnboundedReceiver<Result<Bytes, String>>>,
    /// Byte-budget: seeded with `cap` permits. The producer acquires
    /// `min(chunk.len(), cap)` permits BEFORE sending a chunk (backpressure); the
    /// consumer releases the same count as it hands those bytes back.
    permits: Arc<tokio::sync::Semaphore>,
    /// The byte-budget ceiling (`STREAM_READAHEAD_CAP_BYTES` in production). Kept
    /// so the consumer clamps its permit release identically to the producer's
    /// acquire — keeping the accounting symmetric for any `cap`.
    cap: usize,
    /// A stream error observed while coalescing after good bytes were already
    /// buffered — surfaced on the *next* read so the good bytes aren't dropped.
    pending_err: std::sync::Mutex<Option<String>>,
    /// Cancels the read-ahead task (drops the reqwest body/connection).
    task: tokio::task::AbortHandle,
}

/// `Mutex<HashMap<u64, StreamEntry>>` + an `AtomicU64` id allocator. Ids start at 1.
#[derive(Default)]
pub struct StreamRegistry {
    map: std::sync::Mutex<HashMap<u64, Arc<StreamEntry>>>,
    next_id: AtomicU64,
}

impl StreamRegistry {
    fn insert(&self, entry: Arc<StreamEntry>) -> u64 {
        // Start at 1 so a stream id is never the falsy `0` on the JS side.
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        self.map.lock().unwrap().insert(id, entry);
        id
    }

    fn get(&self, id: u64) -> Option<Arc<StreamEntry>> {
        self.map.lock().unwrap().get(&id).cloned()
    }

    fn remove(&self, id: u64) -> Option<Arc<StreamEntry>> {
        self.map.lock().unwrap().remove(&id)
    }
}

/// Remove + abort a stream. Idempotent: an unknown id is a no-op.
fn abort_stream(registry: &StreamRegistry, id: u64) {
    if let Some(entry) = registry.remove(id) {
        entry.task.abort();
        // Wake any producer parked on the byte-budget so it observes the drop.
        entry.permits.close();
        // Observability: confirms the fetchAbort IPC actually reached Rust and
        // tore down the registry entry (as opposed to the guest-side abort
        // path in streams.ts's dropAndError, which surfaces AbortError to the
        // guest unconditionally and fire-and-forgets this call). No log/
        // tracing crate is wired into this binary; `eprintln!` matches the
        // existing convention for this kind of line (see service_ipc.rs).
        eprintln!("[pidroid:net-fetch] aborted stream {id}");
    }
}

/// Shared request-build + per-origin approval + manual redirect loop used by BOTH
/// buffered `net_fetch` and streaming `net_fetch_open`. Approval is checked at the
/// initial origin and at every redirect hop; a miss returns the verbatim
/// `NeedsApproval:...` string BEFORE any request body is sent. Returns the final
/// `reqwest::Response` (body not yet drained) plus its metadata.
async fn fetch_with_approval(
    store: &ApprovalStore,
    req: &NetFetchMeta,
    body: Option<Vec<u8>>,
) -> Result<FetchOutcome, String> {
    let mut current = url::Url::parse(&req.url).map_err(|e| format!("invalid URL: {e}"))?;
    // Method, body and headers are MUTATED across hops: a followed 301/302/303
    // redirect rewrites POST→GET, drops the body, and strips body/credential
    // headers (see plan_redirect + the redirect branch below).
    let mut method = reqwest::Method::from_bytes(req.method.as_deref().unwrap_or("GET").as_bytes())
        .map_err(|e| format!("invalid method: {e}"))?;
    let mut body = body;
    let mut headers = req.headers.clone();

    // WHATWG RequestRedirect. Default `follow`. `mode`/`credentials` are RECORDED
    // on NetFetchMeta but intentionally NO-OPS on this transport: reqwest is a
    // native HTTP client with no browser origin model — there is no CORS check to
    // run (so `mode` cannot change the response into an opaque/cors filtered type;
    // a normal response stays `"basic"`) and no ambient cookie jar or TLS client
    // cert to gate (so `credentials` has nothing to withhold or attach). We do not
    // fake either — e.g. we do NOT drop `Authorization` for `credentials:"omit"`,
    // because the guest sets that header explicitly and stripping it would be an
    // invented, undocumented behavior. Cross-origin `Authorization` stripping on a
    // redirect (below) is a *redirect* security rule, unrelated to `credentials`.
    let redirect_mode = req.redirect.as_deref().unwrap_or("follow");

    // Manual redirect handling so each new origin is approval-checked.
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.to_string())?;

    let mut redirects = 0usize;
    loop {
        // Approval gate — per origin, every hop. Propagates NeedsApproval verbatim
        // BEFORE the request (and its body) is sent.
        let origin = origin_of(&current)?;
        store.check(&ApprovalScope { action: "network_fetch".into(), target: origin })?;

        let mut builder = client.request(method.clone(), current.clone());
        for (k, v) in &headers {
            builder = builder.header(k, v);
        }
        if let Some(b) = &body {
            builder = builder.body(b.clone());
        }
        let resp = builder.send().await.map_err(|e| e.to_string())?;
        let status = resp.status();

        if status.is_redirection() {
            if let Some(loc) = resp.headers().get(reqwest::header::LOCATION) {
                match redirect_mode {
                    // Do NOT follow: return an opaque-redirect filtered response
                    // (empty body, status 0). The redirect response body is never
                    // read (`resp` is dropped here).
                    "manual" => return Ok(opaque_redirect_outcome()),
                    // A redirect under redirect mode "error" is a network error →
                    // the guest's fetch() rejects with a TypeError.
                    "error" => return Err("redirect encountered under redirect mode 'error'".into()),
                    // "follow" (and any unknown value, treated as the default):
                    // apply method rewriting below and continue the loop.
                    _ => {}
                }
                redirects += 1;
                if redirects > MAX_REDIRECTS {
                    return Err("too many redirects".into());
                }
                let loc = loc.to_str().map_err(|_| "invalid Location header".to_string())?;
                let target = current
                    .join(loc)
                    .map_err(|e| format!("invalid redirect target: {e}"))?;

                // Method rewriting + header hygiene per the fetch spec's
                // HTTP-redirect fetch: 301/302 POST→GET, 303 →GET (drop body in
                // both), 307/308 preserve; cross-origin hops strip credentials.
                let plan = plan_redirect(status.as_u16(), &method, target.origin() != current.origin());
                method = plan.method;
                if plan.drop_body {
                    body = None;
                    // The body is gone — strip the request headers that describe it.
                    for h in [
                        "content-type",
                        "content-length",
                        "content-encoding",
                        "content-language",
                        "content-location",
                    ] {
                        remove_header(&mut headers, h);
                    }
                }
                if plan.cross_origin {
                    // Fetch-spec security: never forward credentials across origins.
                    remove_header(&mut headers, "authorization");
                    remove_header(&mut headers, "cookie");
                }
                current = target;
                // NOTE (pre-existing, orthogonal to method rewriting): a new-origin
                // NeedsApproval rejects the whole command and `withApproval` replays
                // it from scratch, so a non-idempotent request (e.g. POST) to an
                // already-approved origin that then redirects to a not-yet-approved
                // origin is re-sent to the already-approved origin on every replay.
                // Each origin is still individually gated — a correctness footgun,
                // not a security hole. Side-effect-safe replay is still deferred.
                continue;
            }
        }

        let status_text = status.canonical_reason().unwrap_or("").to_string();
        let headers: Vec<(String, String)> = resp
            .headers()
            .iter()
            .filter_map(|(k, v)| v.to_str().ok().map(|s| (k.as_str().to_string(), s.to_string())))
            .collect();
        let final_url = resp.url().to_string();

        return Ok(FetchOutcome {
            resp: Some(resp),
            status: status.as_u16(),
            status_text,
            final_url,
            headers,
            redirected: redirects > 0,
            response_type: "basic".to_string(),
        });
    }
}

/// Spawn the per-stream read-ahead task and return its registry entry. Eagerly
/// drains `stream`, acquiring `min(chunk.len(), cap)` byte-permits before sending
/// each chunk (server-facing backpressure at `cap`). A stream error is forwarded
/// as `Err(_)` then the task ends; EOF simply ends the task (dropping `tx`).
fn spawn_readahead<S>(stream: S, cap: usize) -> Arc<StreamEntry>
where
    S: futures_util::Stream<Item = Result<Bytes, String>> + Send + 'static,
{
    // Unbounded channel for the chunks themselves; the byte-budget (semaphore),
    // NOT the message count, enforces STREAM_READAHEAD_CAP_BYTES.
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Result<Bytes, String>>();
    let permits = Arc::new(tokio::sync::Semaphore::new(cap));
    let producer_permits = permits.clone();

    let handle = tokio::spawn(async move {
        let mut stream = Box::pin(stream);
        while let Some(item) = stream.next().await {
            match item {
                Ok(chunk) => {
                    if chunk.is_empty() {
                        continue;
                    }
                    // Acquire byte-permits BEFORE sending: this blocks the
                    // producer (and thus the server) once `cap` bytes are in
                    // flight. Clamp to `cap` so a single oversized chunk can never
                    // deadlock (it is let through one-at-a-time). `.forget()` keeps
                    // the permits held until the consumer releases them.
                    let want = std::cmp::min(chunk.len(), cap) as u32;
                    match producer_permits.acquire_many(want).await {
                        Ok(p) => p.forget(),
                        // Semaphore closed => stream aborted/dropped; stop.
                        Err(_) => break,
                    }
                    if tx.send(Ok(chunk)).is_err() {
                        break; // consumer gone
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(e));
                    break;
                }
            }
        }
        // Task end drops `tx` => the consumer's next recv() returns None (EOF).
    });

    Arc::new(StreamEntry {
        rx: tokio::sync::Mutex::new(rx),
        permits,
        cap,
        pending_err: std::sync::Mutex::new(None),
        task: handle.abort_handle(),
    })
}

/// Await + coalesce the next slice from `entry`, bounded by `idle`. Returns
/// `done: true` (empty payload) on EOF, `Err` on stream/timeout error.
async fn read_next(
    entry: &StreamEntry,
    max_bytes: usize,
    idle: Duration,
) -> Result<ReadChunk, String> {
    // One reader per stream: holding this async lock across the awaits below is
    // intentional and never contended in practice (the guest pulls serially).
    let mut rx = entry.rx.lock().await;

    // A stream error seen while coalescing a previous read is surfaced here,
    // after the good bytes that preceded it were already delivered.
    if let Some(err) = entry.pending_err.lock().unwrap().take() {
        return Err(err);
    }

    // Await the first slice, bounded so a stalled server can't hang the read.
    let first = match tokio::time::timeout(idle, rx.recv()).await {
        Err(_elapsed) => return Err("net_fetch_read: timed out waiting for stream data".into()),
        Ok(None) => return Ok(ReadChunk { done: true, payload: Vec::new() }), // EOF
        Ok(Some(Err(e))) => return Err(e),                                    // stream error
        Ok(Some(Ok(chunk))) => chunk,
    };

    let mut released = std::cmp::min(first.len(), entry.cap);
    let mut buf: Vec<u8> = Vec::with_capacity(first.len());
    buf.extend_from_slice(&first);

    // Greedily coalesce any already-buffered chunks, up to `max_bytes`. Whole
    // chunks only — the first chunk is always returned in full.
    while buf.len() < max_bytes {
        match rx.try_recv() {
            Ok(Ok(chunk)) => {
                released += std::cmp::min(chunk.len(), entry.cap);
                buf.extend_from_slice(&chunk);
            }
            Ok(Err(e)) => {
                // Deliver the good bytes now; surface the error on the next read.
                *entry.pending_err.lock().unwrap() = Some(e);
                break;
            }
            Err(tokio::sync::mpsc::error::TryRecvError::Empty) => break,
            Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => break,
        }
    }

    // Release the byte-budget for the bytes we're handing back, letting the
    // read-ahead producer advance by exactly that many bytes.
    entry.permits.add_permits(released);

    Ok(ReadChunk { done: false, payload: buf })
}

/// Whether a `net_fetch_read`/`read_next` error is the idle-timeout error (as
/// opposed to a terminal stream error). A timeout is retryable — the stream may
/// still deliver bytes — so the registry entry is KEPT; a terminal stream error
/// means the stream is dead and its entry should be dropped. Keyed on the
/// timeout message read_next emits (see `read_next`'s `timeout` arm).
fn is_read_timeout_error(err: &str) -> bool {
    err.contains("timed out")
}

/// Read the next slice for `id`, evicting its registry entry when the stream is
/// finished: on EOF (`done`) OR on a TERMINAL (non-timeout) stream error. Both
/// mean the read-ahead task/connection should be dropped now rather than leaked
/// until an explicit abort or process exit (roll-up review T1). A timeout keeps
/// the entry so the guest can retry the read.
async fn read_and_evict_if_done(
    registry: &StreamRegistry,
    id: u64,
    entry: &StreamEntry,
    max_bytes: usize,
    idle: Duration,
) -> Result<ReadChunk, String> {
    match read_next(entry, max_bytes, idle).await {
        Ok(chunk) => {
            if chunk.done {
                // EOF — drop the entry (its read-ahead task has already ended).
                registry.remove(id);
            }
            Ok(chunk)
        }
        Err(e) => {
            if !is_read_timeout_error(&e) {
                // Terminal stream error: the stream is dead, so drop its entry
                // (and its read-ahead task/connection) instead of leaking it.
                registry.remove(id);
            }
            Err(e)
        }
    }
}

#[tauri::command]
pub async fn net_fetch_open(
    store: State<'_, ApprovalStore>,
    registry: State<'_, StreamRegistry>,
    request: tauri::ipc::Request<'_>,
) -> Result<tauri::ipc::Response, String> {
    let raw = crate::binary_envelope::invoke_body_bytes(request.body())
        .map_err(|e| format!("net_fetch_open: {e}"))?;
    let (meta_json, payload) = crate::binary_envelope::decode_envelope(&raw)?;
    let req: NetFetchMeta =
        serde_json::from_str(&meta_json).map_err(|e| format!("net_fetch_open meta: {e}"))?;
    let body: Option<Vec<u8>> = req.has_body.then(|| payload.to_vec());

    // Approval + redirects run to completion BEFORE any read-ahead / first byte.
    let outcome = fetch_with_approval(&store, &req, body).await?;

    // An opaque-redirect outcome (`redirect: "manual"`) has no body to stream —
    // register an already-empty stream so the guest's first read yields EOF.
    let entry = match outcome.resp {
        Some(resp) => {
            let stream = resp.bytes_stream().map(|r| r.map_err(|e| e.to_string()));
            spawn_readahead(stream, STREAM_READAHEAD_CAP_BYTES)
        }
        None => spawn_readahead(
            futures_util::stream::empty::<Result<Bytes, String>>(),
            STREAM_READAHEAD_CAP_BYTES,
        ),
    };
    let stream_id = registry.insert(entry);

    let meta = NetFetchOpenMeta {
        stream_id,
        status: outcome.status,
        status_text: outcome.status_text,
        url: outcome.final_url,
        redirected: outcome.redirected,
        // "basic" normally, "opaqueredirect" for a manual-mode redirect.
        response_type: outcome.response_type,
        headers: outcome.headers,
    };
    let meta_json = serde_json::to_string(&meta).map_err(|e| e.to_string())?;
    Ok(tauri::ipc::Response::new(
        crate::binary_envelope::encode_envelope(&meta_json, &[]),
    ))
}

#[tauri::command]
pub async fn net_fetch_read(
    registry: State<'_, StreamRegistry>,
    request: tauri::ipc::Request<'_>,
) -> Result<tauri::ipc::Response, String> {
    let raw = crate::binary_envelope::invoke_body_bytes(request.body())
        .map_err(|e| format!("net_fetch_read: {e}"))?;
    let (meta_json, _payload) = crate::binary_envelope::decode_envelope(&raw)?;
    let req: NetFetchReadMeta =
        serde_json::from_str(&meta_json).map_err(|e| format!("net_fetch_read meta: {e}"))?;

    let entry = registry
        .get(req.stream_id)
        .ok_or_else(|| format!("net_fetch_read: unknown stream id {}", req.stream_id))?;
    let max_bytes = req.max_bytes.unwrap_or(STREAM_READ_COALESCE_BYTES).max(1);

    // Evicts the entry on EOF or on a terminal (non-timeout) stream error; a
    // timeout is retryable and keeps the entry. See read_and_evict_if_done.
    let chunk =
        read_and_evict_if_done(&registry, req.stream_id, &entry, max_bytes, STREAM_READ_IDLE_TIMEOUT)
            .await?;
    let meta = NetFetchReadResponseMeta { done: chunk.done };
    let meta_json = serde_json::to_string(&meta).map_err(|e| e.to_string())?;
    Ok(tauri::ipc::Response::new(
        crate::binary_envelope::encode_envelope(&meta_json, &chunk.payload),
    ))
}

#[tauri::command]
pub fn net_fetch_abort(
    registry: State<'_, StreamRegistry>,
    request: tauri::ipc::Request<'_>,
) -> Result<(), String> {
    let raw = crate::binary_envelope::invoke_body_bytes(request.body())
        .map_err(|e| format!("net_fetch_abort: {e}"))?;
    let (meta_json, _payload) = crate::binary_envelope::decode_envelope(&raw)?;
    let req: NetFetchAbortMeta =
        serde_json::from_str(&meta_json).map_err(|e| format!("net_fetch_abort meta: {e}"))?;
    abort_stream(&registry, req.stream_id);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::approval_policy::{ApprovalLifetime, ApprovalStore};
    use std::time::Duration;

    #[test]
    fn origin_of_omits_default_port_and_keeps_custom() {
        let u = url::Url::parse("https://api.github.com/repos/x").unwrap();
        assert_eq!(origin_of(&u).unwrap(), "https://api.github.com");
        let u = url::Url::parse("https://example.com:8443/y").unwrap();
        assert_eq!(origin_of(&u).unwrap(), "https://example.com:8443");
    }

    #[test]
    fn origin_of_rejects_non_http_schemes() {
        let u = url::Url::parse("file:///etc/passwd").unwrap();
        assert!(origin_of(&u).unwrap_err().contains("unsupported scheme"));
        let u = url::Url::parse("ftp://host/x").unwrap();
        assert!(origin_of(&u).is_err());
    }

    #[test]
    fn approval_gate_needs_then_grants_for_origin() {
        let store = ApprovalStore::new();
        let scope = ApprovalScope { action: "network_fetch".into(), target: "https://api.github.com".into() };
        let err = store.check(&scope).unwrap_err();
        assert!(err.starts_with("NeedsApproval:"));
        assert!(err.ends_with(":network_fetch:https://api.github.com"));
        let token = err.split(':').nth(1).unwrap().to_string();
        store.grant(&token, ApprovalLifetime::Session).unwrap();
        assert!(store.check(&scope).is_ok());
    }

    #[test]
    fn meta_deserializes_camel_case_and_defaults() {
        let m: NetFetchMeta =
            serde_json::from_str(r#"{"url":"https://x.test/","method":"POST","headers":[],"hasBody":true}"#).unwrap();
        assert!(m.has_body);
        let m: NetFetchMeta = serde_json::from_str(r#"{"url":"https://x.test/"}"#).unwrap();
        assert!(!m.has_body);
    }

    #[test]
    fn response_meta_serializes_camel_case() {
        let meta = NetFetchResponseMeta {
            status: 200, status_text: "OK".into(), url: "https://x.test/".into(),
            headers: vec![], truncated: false, response_type: "basic".into(),
        };
        let json = serde_json::to_string(&meta).unwrap();
        assert!(json.contains("\"statusText\""));
        assert!(json.contains("\"responseType\":\"basic\""));
        assert!(!json.contains("\"body"));
    }

    #[test]
    fn request_envelope_round_trip() {
        let env = crate::binary_envelope::encode_envelope(
            r#"{"url":"https://x.test/","hasBody":true}"#, &[1, 0, 255]);
        let (meta_json, payload) = crate::binary_envelope::decode_envelope(&env).unwrap();
        let meta: NetFetchMeta = serde_json::from_str(&meta_json).unwrap();
        assert_eq!(meta.url, "https://x.test/");
        assert_eq!(payload, &[1, 0, 255]);
    }

    // ---- Phase 2C streaming ------------------------------------------------

    fn chunk_stream(
        chunks: Vec<&'static [u8]>,
    ) -> impl futures_util::Stream<Item = Result<Bytes, String>> {
        futures_util::stream::iter(
            chunks
                .into_iter()
                .map(|c| Ok(Bytes::from_static(c)))
                .collect::<Vec<_>>(),
        )
    }

    // (a) Approval fires BEFORE any request is sent / read-ahead spawned. The
    // shared helper that net_fetch_open runs first returns the verbatim
    // NeedsApproval string on an ungranted origin, so no byte ever leaves.
    #[tokio::test]
    async fn open_helper_checks_approval_before_first_byte() {
        let store = ApprovalStore::new();
        let meta = NetFetchMeta {
            url: "https://api.github.com/repos/x".into(),
            method: None,
            headers: vec![],
            has_body: false,
            redirect: None,
            mode: None,
            credentials: None,
        };
        let err = fetch_with_approval(&store, &meta, None).await.unwrap_err();
        assert!(err.starts_with("NeedsApproval:"), "got: {err}");
        assert!(err.ends_with(":network_fetch:https://api.github.com"), "got: {err}");
    }

    // (b) open -> read -> read -> EOF reassembles the exact body, in order.
    // maxBytes=6 forces the two source chunks across two reads.
    #[tokio::test]
    async fn read_cycle_reassembles_body_in_order() {
        let entry = spawn_readahead(chunk_stream(vec![b"hello ", b"world"]), STREAM_READAHEAD_CAP_BYTES);
        let mut out = Vec::new();
        let mut reads = 0;
        loop {
            let rc = read_next(&entry, 6, STREAM_READ_IDLE_TIMEOUT).await.unwrap();
            if rc.done {
                break;
            }
            out.extend_from_slice(&rc.payload);
            reads += 1;
            assert!(reads < 10, "runaway read loop");
        }
        assert_eq!(out, b"hello world");
    }

    // (c) abort mid-stream removes the registry entry and the next read on the
    // (still-held) entry observes EOF rather than hanging; abort is idempotent.
    #[tokio::test]
    async fn abort_removes_entry_and_stops_stream() {
        let registry = StreamRegistry::default();
        // one chunk, then a never-ending tail => genuinely "mid-stream".
        let stream = futures_util::stream::iter(vec![Ok::<_, String>(Bytes::from_static(b"partial"))])
            .chain(futures_util::stream::pending::<Result<Bytes, String>>());
        let entry = spawn_readahead(stream, STREAM_READAHEAD_CAP_BYTES);
        let id = registry.insert(entry.clone());

        let rc = read_next(&entry, STREAM_READ_COALESCE_BYTES, STREAM_READ_IDLE_TIMEOUT)
            .await
            .unwrap();
        assert_eq!(rc.payload, b"partial");
        assert!(!rc.done);

        abort_stream(&registry, id);
        assert!(registry.get(id).is_none(), "entry must be dropped on abort");

        // Producer aborted => tx dropped => next read yields EOF, bounded so it
        // cannot hang.
        let rc2 = read_next(&entry, STREAM_READ_COALESCE_BYTES, Duration::from_secs(5))
            .await
            .unwrap();
        assert!(rc2.done);

        // Idempotent: aborting an unknown/already-removed id is a no-op.
        abort_stream(&registry, id);
    }

    // (c2) A TERMINAL (non-timeout) stream error drops the registry entry (roll-up
    // review T1): a dead stream must not leak its read-ahead task/connection until
    // an explicit abort or process exit. Mirrors (c)'s registry-state style.
    #[tokio::test]
    async fn terminal_read_error_drops_entry() {
        let registry = StreamRegistry::default();
        // A stream that immediately yields a terminal error (no good bytes first).
        let stream =
            futures_util::stream::iter(vec![Err::<Bytes, String>("connection reset".to_string())]);
        let entry = spawn_readahead(stream, STREAM_READAHEAD_CAP_BYTES);
        let id = registry.insert(entry.clone());

        let err = read_and_evict_if_done(
            &registry,
            id,
            &entry,
            STREAM_READ_COALESCE_BYTES,
            STREAM_READ_IDLE_TIMEOUT,
        )
        .await
        .unwrap_err();
        assert!(err.contains("connection reset"), "got: {err}");
        assert!(
            registry.get(id).is_none(),
            "a terminal stream error must drop the registry entry"
        );
    }

    // (c3) A read TIMEOUT (as opposed to a terminal error) is retryable, so the
    // entry is KEPT — the stalled server may still deliver bytes on a later read.
    #[tokio::test]
    async fn read_timeout_keeps_entry_for_retry() {
        let registry = StreamRegistry::default();
        let entry = spawn_readahead(
            futures_util::stream::pending::<Result<Bytes, String>>(),
            STREAM_READAHEAD_CAP_BYTES,
        );
        let id = registry.insert(entry.clone());

        let err = read_and_evict_if_done(
            &registry,
            id,
            &entry,
            STREAM_READ_COALESCE_BYTES,
            Duration::from_millis(50),
        )
        .await
        .unwrap_err();
        assert!(err.contains("timed out"), "got: {err}");
        assert!(
            registry.get(id).is_some(),
            "a read timeout is retryable and must keep the registry entry"
        );
    }

    // (d) A producer faster than the consumer does not grow unboundedly: with a
    // tiny cap and no consumption, the producer blocks once the cap is in flight.
    #[tokio::test]
    async fn read_ahead_is_bounded_by_cap() {
        const CAP: usize = 100;
        // 50 chunks * 10 bytes = 500 bytes total, all immediately available.
        let chunks: Vec<Result<Bytes, String>> =
            (0u8..50).map(|i| Ok(Bytes::from(vec![i; 10]))).collect();
        let entry = spawn_readahead(futures_util::stream::iter(chunks), CAP);

        // Let the producer run as far as the byte-budget allows, without reading.
        tokio::time::sleep(Duration::from_millis(50)).await;
        // It has acquired the entire cap and is now blocked: only `cap` bytes are
        // in flight, not the whole 500-byte body.
        assert_eq!(entry.permits.available_permits(), 0);

        // Draining releases budget; the producer resumes and delivers everything.
        let mut out = Vec::new();
        loop {
            let rc = read_next(&entry, CAP, Duration::from_secs(5)).await.unwrap();
            if rc.done {
                break;
            }
            out.extend_from_slice(&rc.payload);
        }
        assert_eq!(out.len(), 500);
        for (i, b) in out.iter().enumerate() {
            assert_eq!(*b, (i / 10) as u8, "byte {i} out of order");
        }
    }

    // (e) A stalled stream makes net_fetch_read time out with an Err, not hang.
    #[tokio::test]
    async fn read_times_out_on_stalled_stream() {
        let entry = spawn_readahead(
            futures_util::stream::pending::<Result<Bytes, String>>(),
            STREAM_READAHEAD_CAP_BYTES,
        );
        let err = read_next(&entry, STREAM_READ_COALESCE_BYTES, Duration::from_millis(50))
            .await
            .unwrap_err();
        assert!(err.contains("timed out"), "got: {err}");
    }

    // ---- Phase 2C redirect-mode + method rewriting -------------------------

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    // -- pure redirect-decision helpers --------------------------------------

    #[test]
    fn plan_redirect_301_302_only_rewrites_post() {
        // 301/302 rewrite POST→GET (dropping the body) but preserve other methods.
        let get = plan_redirect(301, &reqwest::Method::GET, false);
        assert_eq!(get.method, reqwest::Method::GET);
        assert!(!get.drop_body);

        let post = plan_redirect(302, &reqwest::Method::POST, false);
        assert_eq!(post.method, reqwest::Method::GET);
        assert!(post.drop_body);

        let put = plan_redirect(301, &reqwest::Method::PUT, false);
        assert_eq!(put.method, reqwest::Method::PUT);
        assert!(!put.drop_body);
    }

    #[test]
    fn plan_redirect_303_rewrites_all_but_head() {
        let put = plan_redirect(303, &reqwest::Method::PUT, false);
        assert_eq!(put.method, reqwest::Method::GET);
        assert!(put.drop_body);

        let head = plan_redirect(303, &reqwest::Method::HEAD, false);
        assert_eq!(head.method, reqwest::Method::HEAD);
        assert!(!head.drop_body);
    }

    #[test]
    fn plan_redirect_307_308_preserve_method_and_body() {
        for code in [307u16, 308] {
            let p = plan_redirect(code, &reqwest::Method::POST, false);
            assert_eq!(p.method, reqwest::Method::POST, "code {code}");
            assert!(!p.drop_body, "code {code}");
        }
    }

    #[test]
    fn plan_redirect_flags_cross_origin() {
        assert!(plan_redirect(302, &reqwest::Method::GET, true).cross_origin);
        assert!(!plan_redirect(302, &reqwest::Method::GET, false).cross_origin);
    }

    #[test]
    fn opaque_redirect_outcome_has_spec_fields() {
        let o = opaque_redirect_outcome();
        assert_eq!(o.status, 0);
        assert_eq!(o.response_type, "opaqueredirect");
        assert!(o.resp.is_none());
        assert!(!o.redirected);
        assert_eq!(o.final_url, "");
        assert!(o.headers.is_empty());
    }

    #[test]
    fn remove_header_is_case_insensitive() {
        let mut h = vec![
            ("Content-Type".to_string(), "x".to_string()),
            ("X-Keep".to_string(), "y".to_string()),
        ];
        remove_header(&mut h, "content-type");
        assert_eq!(h, vec![("X-Keep".to_string(), "y".to_string())]);
    }

    // -- loopback HTTP/1.1 server for end-to-end redirect tests ---------------
    //
    // A tiny one-request-per-connection HTTP/1.1 server (tokio, no extra dep).
    // `route` maps each request to a response; every request is recorded so a
    // test can assert on method/body/headers actually sent to each hop.

    #[derive(Clone, Debug)]
    struct RecordedRequest {
        method: String,
        path: String,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    }

    struct SrvResp {
        status: u16,
        reason: &'static str,
        location: Option<String>,
        body: Vec<u8>,
    }

    impl SrvResp {
        fn redirect(status: u16, reason: &'static str, location: &str) -> Self {
            SrvResp { status, reason, location: Some(location.to_string()), body: Vec::new() }
        }
        fn ok(body: &str) -> Self {
            SrvResp { status: 200, reason: "OK", location: None, body: body.as_bytes().to_vec() }
        }
    }

    fn header_present(headers: &[(String, String)], name: &str) -> bool {
        headers.iter().any(|(k, _)| k.eq_ignore_ascii_case(name))
    }

    async fn read_one_request(sock: &mut tokio::net::TcpStream) -> Option<RecordedRequest> {
        let mut buf: Vec<u8> = Vec::new();
        let head_end = loop {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos;
            }
            let mut tmp = [0u8; 2048];
            let n = sock.read(&mut tmp).await.ok()?;
            if n == 0 {
                return None;
            }
            buf.extend_from_slice(&tmp[..n]);
        };
        let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
        let mut lines = head.split("\r\n");
        let mut rl = lines.next()?.split_whitespace();
        let method = rl.next()?.to_string();
        let path = rl.next()?.to_string();
        let mut headers = Vec::new();
        let mut content_length = 0usize;
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                let (k, v) = (k.trim().to_string(), v.trim().to_string());
                if k.eq_ignore_ascii_case("content-length") {
                    content_length = v.parse().unwrap_or(0);
                }
                headers.push((k, v));
            }
        }
        let mut body = buf[head_end + 4..].to_vec();
        while body.len() < content_length {
            let mut tmp = [0u8; 2048];
            let n = sock.read(&mut tmp).await.ok()?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&tmp[..n]);
        }
        Some(RecordedRequest { method, path, headers, body })
    }

    async fn spawn_test_server<F>(route: F) -> (String, Arc<std::sync::Mutex<Vec<RecordedRequest>>>)
    where
        F: Fn(&RecordedRequest) -> SrvResp + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let log = Arc::new(std::sync::Mutex::new(Vec::<RecordedRequest>::new()));
        let log2 = log.clone();
        let route = Arc::new(route);
        tokio::spawn(async move {
            loop {
                let (mut sock, _) = match listener.accept().await {
                    Ok(x) => x,
                    Err(_) => break,
                };
                let log = log2.clone();
                let route = route.clone();
                tokio::spawn(async move {
                    if let Some(req) = read_one_request(&mut sock).await {
                        let resp = route(&req);
                        log.lock().unwrap().push(req);
                        let mut out = format!("HTTP/1.1 {} {}\r\n", resp.status, resp.reason);
                        if let Some(loc) = &resp.location {
                            out.push_str(&format!("Location: {loc}\r\n"));
                        }
                        out.push_str(&format!("Content-Length: {}\r\n", resp.body.len()));
                        out.push_str("Connection: close\r\n\r\n");
                        let _ = sock.write_all(out.as_bytes()).await;
                        let _ = sock.write_all(&resp.body).await;
                        let _ = sock.flush().await;
                    }
                });
            }
        });
        (base, log)
    }

    fn grant_origin(store: &ApprovalStore, origin: &str) {
        let scope = ApprovalScope { action: "network_fetch".into(), target: origin.into() };
        if let Err(e) = store.check(&scope) {
            let token = e.split(':').nth(1).unwrap().to_string();
            store.grant(&token, ApprovalLifetime::Session).unwrap();
        }
    }

    fn redirect_meta(
        url: &str,
        method: &str,
        redirect: &str,
        has_body: bool,
        headers: Vec<(String, String)>,
    ) -> NetFetchMeta {
        NetFetchMeta {
            url: url.into(),
            method: Some(method.into()),
            headers,
            has_body,
            redirect: Some(redirect.into()),
            mode: None,
            credentials: None,
        }
    }

    async fn drain(outcome: &mut FetchOutcome) -> Vec<u8> {
        let mut buf = Vec::new();
        if let Some(resp) = outcome.resp.take() {
            let mut stream = resp.bytes_stream();
            while let Some(chunk) = stream.next().await {
                buf.extend_from_slice(&chunk.unwrap());
            }
        }
        buf
    }

    // redirect: "manual" — the redirect is NOT followed; an opaque-redirect
    // response (status 0, type opaqueredirect, no body, redirected:false) is
    // returned and the redirect target is never requested.
    #[tokio::test]
    async fn redirect_manual_yields_opaque_without_following() {
        let (base, log) = spawn_test_server(|req| {
            if req.path == "/start" {
                SrvResp::redirect(302, "Found", "/dest")
            } else {
                SrvResp::ok("SHOULD NOT REACH")
            }
        })
        .await;
        let store = ApprovalStore::new();
        grant_origin(&store, &base);
        let m = redirect_meta(&format!("{base}/start"), "GET", "manual", false, vec![]);
        let mut outcome = fetch_with_approval(&store, &m, None).await.unwrap();
        assert_eq!(outcome.status, 0);
        assert_eq!(outcome.response_type, "opaqueredirect");
        assert!(outcome.resp.is_none());
        assert!(!outcome.redirected);
        assert_eq!(outcome.final_url, "");
        assert!(drain(&mut outcome).await.is_empty());
        let paths: Vec<String> = log.lock().unwrap().iter().map(|r| r.path.clone()).collect();
        assert_eq!(paths, vec!["/start".to_string()]);
    }

    // redirect: "error" — a redirect is a network error → Err (guest rejects
    // with a TypeError).
    #[tokio::test]
    async fn redirect_error_mode_is_network_error() {
        let (base, _log) =
            spawn_test_server(|_| SrvResp::redirect(302, "Found", "/dest")).await;
        let store = ApprovalStore::new();
        grant_origin(&store, &base);
        let m = redirect_meta(&format!("{base}/start"), "GET", "error", false, vec![]);
        let err = fetch_with_approval(&store, &m, None).await.unwrap_err();
        assert!(err.contains("redirect"), "got: {err}");
    }

    // follow (default) 302: POST→GET, body dropped, body-describing headers
    // stripped; same-origin so Authorization is preserved.
    #[tokio::test]
    async fn follow_302_rewrites_post_to_get_and_drops_body() {
        let (base, log) = spawn_test_server(|req| {
            if req.path == "/start" {
                SrvResp::redirect(302, "Found", "/dest")
            } else {
                SrvResp::ok("done")
            }
        })
        .await;
        let store = ApprovalStore::new();
        grant_origin(&store, &base);
        let m = redirect_meta(
            &format!("{base}/start"),
            "POST",
            "follow",
            true,
            vec![
                ("content-type".into(), "text/plain".into()),
                ("authorization".into(), "Bearer keep-me".into()),
            ],
        );
        let mut outcome = fetch_with_approval(&store, &m, Some(b"payload".to_vec()))
            .await
            .unwrap();
        assert_eq!(outcome.status, 200);
        assert!(outcome.redirected);
        assert_eq!(drain(&mut outcome).await, b"done");

        let reqs = log.lock().unwrap().clone();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0].method, "POST");
        assert_eq!(reqs[0].body, b"payload");
        // Rewritten hop: GET, no body, content-type stripped, auth preserved
        // (same origin).
        assert_eq!(reqs[1].method, "GET");
        assert!(reqs[1].body.is_empty());
        assert!(!header_present(&reqs[1].headers, "content-type"));
        assert!(header_present(&reqs[1].headers, "authorization"));
    }

    // follow 303: every method except HEAD (here PUT) becomes GET, body dropped.
    #[tokio::test]
    async fn follow_303_rewrites_put_to_get_and_drops_body() {
        let (base, log) = spawn_test_server(|req| {
            if req.path == "/start" {
                SrvResp::redirect(303, "See Other", "/dest")
            } else {
                SrvResp::ok("ok")
            }
        })
        .await;
        let store = ApprovalStore::new();
        grant_origin(&store, &base);
        let m = redirect_meta(&format!("{base}/start"), "PUT", "follow", true, vec![]);
        let outcome = fetch_with_approval(&store, &m, Some(b"data".to_vec()))
            .await
            .unwrap();
        assert_eq!(outcome.status, 200);
        let reqs = log.lock().unwrap().clone();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0].method, "PUT");
        assert_eq!(reqs[1].method, "GET");
        assert!(reqs[1].body.is_empty());
    }

    // follow 307: method AND body preserved.
    #[tokio::test]
    async fn follow_307_preserves_method_and_body() {
        let (base, log) = spawn_test_server(|req| {
            if req.path == "/start" {
                SrvResp::redirect(307, "Temporary Redirect", "/dest")
            } else {
                SrvResp::ok("ok")
            }
        })
        .await;
        let store = ApprovalStore::new();
        grant_origin(&store, &base);
        let m = redirect_meta(&format!("{base}/start"), "POST", "follow", true, vec![]);
        let outcome = fetch_with_approval(&store, &m, Some(b"keep-body".to_vec()))
            .await
            .unwrap();
        assert_eq!(outcome.status, 200);
        let reqs = log.lock().unwrap().clone();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[1].method, "POST");
        assert_eq!(reqs[1].body, b"keep-body");
    }

    // A cross-origin redirect strips Authorization (fetch-spec security rule).
    #[tokio::test]
    async fn cross_origin_redirect_strips_authorization() {
        let (base_b, log_b) = spawn_test_server(|_| SrvResp::ok("dest")).await;
        let dest = format!("{base_b}/dest");
        let (base_a, _log_a) = spawn_test_server(move |req| {
            if req.path == "/start" {
                SrvResp::redirect(302, "Found", &dest)
            } else {
                SrvResp::ok("a")
            }
        })
        .await;
        let store = ApprovalStore::new();
        grant_origin(&store, &base_a);
        grant_origin(&store, &base_b);
        let m = redirect_meta(
            &format!("{base_a}/start"),
            "GET",
            "follow",
            false,
            vec![("authorization".into(), "Bearer secret".into())],
        );
        let outcome = fetch_with_approval(&store, &m, None).await.unwrap();
        assert_eq!(outcome.status, 200);
        assert!(outcome.redirected);
        let reqs_b = log_b.lock().unwrap().clone();
        assert_eq!(reqs_b.len(), 1);
        assert!(
            !header_present(&reqs_b[0].headers, "authorization"),
            "Authorization must be stripped on a cross-origin redirect"
        );
    }

    // follow still per-origin approval-checks EVERY hop: with only origin A
    // granted, a redirect to origin B returns NeedsApproval for B and B is never
    // actually requested.
    #[tokio::test]
    async fn follow_checks_approval_at_each_hop() {
        let (base_b, log_b) = spawn_test_server(|_| SrvResp::ok("dest")).await;
        let dest = format!("{base_b}/dest");
        let (base_a, _log_a) =
            spawn_test_server(move |_| SrvResp::redirect(302, "Found", &dest)).await;
        let store = ApprovalStore::new();
        grant_origin(&store, &base_a); // only A
        let m = redirect_meta(&format!("{base_a}/start"), "GET", "follow", false, vec![]);
        let err = fetch_with_approval(&store, &m, None).await.unwrap_err();
        assert!(err.starts_with("NeedsApproval:"), "got: {err}");
        assert!(err.contains(&base_b), "expected approval for origin B, got: {err}");
        assert!(
            log_b.lock().unwrap().is_empty(),
            "origin B must not be requested before approval"
        );
    }
}
