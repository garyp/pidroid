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
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct NetFetchResponseMeta {
    pub status: u16,
    pub status_text: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub truncated: bool,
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
    let mut buf: Vec<u8> = Vec::new();
    let mut truncated = false;
    let mut stream = outcome.resp.bytes_stream();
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

    let meta = NetFetchResponseMeta {
        status: outcome.status,
        status_text: outcome.status_text,
        url: outcome.final_url,
        headers: outcome.headers,
        truncated,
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
    resp: reqwest::Response,
    status: u16,
    status_text: String,
    final_url: String,
    headers: Vec<(String, String)>,
    /// True when at least one redirect hop was followed.
    redirected: bool,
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
    let method = reqwest::Method::from_bytes(req.method.as_deref().unwrap_or("GET").as_bytes())
        .map_err(|e| format!("invalid method: {e}"))?;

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
        for (k, v) in &req.headers {
            builder = builder.header(k, v);
        }
        if let Some(b) = &body {
            builder = builder.body(b.clone());
        }
        let resp = builder.send().await.map_err(|e| e.to_string())?;
        let status = resp.status();

        if status.is_redirection() {
            if let Some(loc) = resp.headers().get(reqwest::header::LOCATION) {
                redirects += 1;
                if redirects > MAX_REDIRECTS {
                    return Err("too many redirects".into());
                }
                let loc = loc.to_str().map_err(|_| "invalid Location header".to_string())?;
                current = current
                    .join(loc)
                    .map_err(|e| format!("invalid redirect target: {e}"))?;
                // NOTE (2B limitation): method/body are re-sent unchanged; 301/302/303
                // POST->GET rewriting is deferred to 2C's redirect-mode handling.
                // NOTE (2B limitation): a new-origin NeedsApproval rejects the whole
                // command and withApproval replays it from scratch, so a non-idempotent
                // request (e.g. POST) to an already-approved origin that then redirects
                // to a not-yet-approved origin gets re-sent to the already-approved
                // origin on every replay attempt. Each origin is still individually
                // gated -- this is a correctness footgun, not a security hole.
                // Side-effect-safe redirect handling is deferred to 2C.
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
            resp,
            status: status.as_u16(),
            status_text,
            final_url,
            headers,
            redirected: redirects > 0,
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

    let stream = outcome.resp.bytes_stream().map(|r| r.map_err(|e| e.to_string()));
    let entry = spawn_readahead(stream, STREAM_READAHEAD_CAP_BYTES);
    let stream_id = registry.insert(entry);

    let meta = NetFetchOpenMeta {
        stream_id,
        status: outcome.status,
        status_text: outcome.status_text,
        url: outcome.final_url,
        redirected: outcome.redirected,
        // Matches the guest's current fixed Response.type; refined in a later 2C task.
        response_type: "basic".to_string(),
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

    let chunk = read_next(&entry, max_bytes, STREAM_READ_IDLE_TIMEOUT).await?;
    if chunk.done {
        // EOF — drop the entry (its read-ahead task has already ended).
        registry.remove(req.stream_id);
    }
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
            headers: vec![], truncated: false,
        };
        let json = serde_json::to_string(&meta).unwrap();
        assert!(json.contains("\"statusText\""));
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
}
