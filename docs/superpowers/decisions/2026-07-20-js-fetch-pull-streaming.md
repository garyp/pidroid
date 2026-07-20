# Decision: streaming `fetch()` response bodies use a pull primitive, not a `Channel`

**Status:** Accepted (2026-07-20)
**Builds on:** [`2026-07-19-binary-envelope-not-channel.md`](2026-07-19-binary-envelope-not-channel.md), [`../specs/2026-07-15-javascript-fetch-network-permissions-design.md`](../specs/2026-07-15-javascript-fetch-network-permissions-design.md) § 10
**Related:** [`../plans/2026-07-15-javascript-fetch-phase-2c-streaming.md`](../plans/2026-07-15-javascript-fetch-phase-2c-streaming.md), [`2026-05-20-foreground-service-ipc.md`](2026-05-20-foreground-service-ipc.md)

## Context

Phase 2B shipped a WHATWG-*aligned* `fetch()` for the `javascript` tool's guest surface, but it was fully buffered: `net_fetch` returns one complete response body per call, capped at `NET_FETCH_BODY_CAP_BYTES` (10 MB) with silent truncation past that. Phase 2C's job was to close the remaining WHATWG gaps — real `response.body` streaming, `AbortSignal` network cancellation, `Blob`/`FormData` bodies, full `redirect` handling — starting with streaming, since the others build on it (a stream is what `AbortSignal` cancels and what `.blob()` eventually drains).

Making `response.body` a real `ReadableStream` requires the response body to arrive incrementally rather than as one round-trip. The design spec's § 10 flagged this as "streaming request/response bodies via a chunked host-call channel (reworking the sync deferred-promise bridge into an event-streamed one)" — i.e. it assumed a push-based `Channel`, mirroring `llm_request.rs`'s `Channel<LlmStreamEvent>` pattern for SSE.

`2026-07-19-binary-envelope-not-channel.md` had already ruled out `Channel` for the *buffered* fs/net bytes-out path, for a reason specific to this codebase: a `Channel`'s events are delivered via `webview.eval()` against the specific webview handle captured at construction, and PiDroid's foreground service can host the agent worker in a *service* WebView that is not the main webview — service-hosted invokes dispatch through the main webview's `on_message`, with no path back into the service WebView's `Channel` callback registry. That finding is about the **outer** Rust↔JS hop (agent worker ↔ main thread via `worker-tauri-proxy`) and does not by itself decide the streaming-body question, which lives one hop further in.

## The finding that forced the same conclusion, for a different reason

`fetch()`'s guest caller sits **two** worker-hops deep: QuickJS engine worker → agent worker → main-thread `worker-tauri-proxy` → Rust. The engine-worker↔agent-worker hop is the existing `js_run`/`js_result`/`js_stream`(console)/`js_host_call`/`js_host_result`/`js_abort` protocol (`src/agent/js-engine/types.ts`) — a plain relay with **no `Channel` support at all**. A `Channel`-based streaming `fetch` would therefore need:

1. A brand-new chunked relay protocol across the inner engine-worker boundary (the outer hop's `Channel` doesn't reach the guest; it would need re-relaying through a new message kind), *and*
2. A push-fed guest `ReadableStream` controller instead of a pull-driven one, *and*
3. Care to keep every chunk at or above whatever byte threshold keeps Tauri off its number-array-eval fallback path on Android (see the "binary invoke bodies never cross Android IPC raw" gotcha in `AGENTS.md`) — a constraint the *existing* one-call-one-result bridge already satisfies via the binary envelope, but a new chunked path would have to re-earn.

That is a second, independent instance of the same underlying problem `2026-07-19-binary-envelope-not-channel.md` found for buffered bytes: any new streaming transport for `fetch()` has to independently solve service-webview routing (or, here, the inner-hop relay problem the outer `Channel` never reaches) that the *existing* request/response bridge already solves.

## Decision

Deliver streaming as a **pull-based primitive** over the existing binary-envelope request/response path — no `Channel`, no new wire-message kinds:

- **Three ordinary Tauri commands**, `net_fetch_open` / `net_fetch_read` / `net_fetch_abort` (`src-tauri/src/net_fetch.rs`), each an `invoke_body_bytes`/`encode_envelope` round-trip exactly like buffered `net_fetch`. `net_fetch_open` runs the shared approval + redirect loop to completion (still gating identically to buffered `net_fetch` — see `docs/architecture/security.md`), then spawns a Tokio task that eagerly drains `resp.bytes_stream()` into a byte-budgeted **read-ahead buffer**, bounded by a semaphore at `STREAM_READAHEAD_CAP_BYTES` (1 MB): the producer acquires permits before sending a chunk, so a slow guest backpressures the *server*, not an unbounded Rust heap allocation. `net_fetch_read(streamId, maxBytes?)` awaits/coalesces the next slice (default coalescing target `STREAM_READ_COALESCE_BYTES` = 256 KB) bounded by `STREAM_READ_IDLE_TIMEOUT` (30 s) so a stalled server errors the read instead of hanging it. `net_fetch_abort(streamId)` drops the registry entry and cancels the read-ahead task; idempotent.
- **Three ordinary `JsHostApi` methods**, `fetchOpen`/`fetchRead`/`fetchAbort` (`src/agent/js-engine/types.ts`), riding the **existing** one-call-one-result `js_host_call`/`js_host_result` pair — the same deferred-promise host-call bridge (`ctx.newFunction` + `ctx.newPromise(nativePromise)`) already used for `fs.*` (and, at the time, buffered `fetch` — see the Consequences update below). No relay protocol change.
- A guest `ReadableStream` (`src/agent/js-engine/guest/streams.ts`) whose underlying source `pull(controller)` performs exactly one `fetchRead` per demand tick, and whose `cancel()` performs `fetchAbort`. This is **pull all the way down**: the guest reader pulls the stream, the stream's `pull()` pulls Rust, and only Rust's read-ahead task runs ahead of the guest (bounded, per above) — natural WHATWG backpressure, no polling, no push machinery to build.

`llm_request` was deliberately **not** converted to this primitive or consolidated with it. It crosses only the outer, Channel-capable agent-worker↔main-thread hop (not the inner two-hop engine-worker path `fetch()` has to cross), it is latency-critical SSE where push is the right fit, and it was not the source of the complexity this decision avoids. A future HTTP-layer refactor could re-express `llm_request` on top of this streaming primitive once proven, but that is out of scope here — see the design spec § 10.

## Why pull, not push, independent of the routing problem

Even setting the inner-hop relay problem aside, pull was the better fit for this specific shape:

- **The source is a single upstream stream with one consumer.** `fetch()` has no fan-out requirement (unlike `llm_request`, which could in principle have multiple listeners on the same event stream); a pull reader is the simpler primitive for a 1:1 producer/consumer relationship.
- **Backpressure is free.** A pull source's `pull()` is only called when the consumer wants more; a push `Channel` needs its own explicit backpressure signal (e.g. an ack event) to avoid unboundedly buffering ahead of a slow guest — which is exactly the buffering problem the read-ahead semaphore now solves explicitly and boundedly on the Rust side instead.
- **Reuses infrastructure instead of adding a class of it.** Every host-callable API in this codebase (`fs.*`, and at the time, buffered `fetch`) is already a one-call-one-result deferred-promise call. Pull keeps `fetchRead` in that same shape — "just another sequential host call" — rather than introducing the first push-event class into the js-engine bridge.
- **No base64/number-array regression.** The whole point of the 2026-07-19 binary-bridge refactor was moving `net_fetch` off base64-in-JSON onto the raw binary envelope. A `Channel`-based chunk stream would need to re-decide that encoding question for every `Chunk` event; the pull commands instead reuse `invoke_body_bytes`/`encode_envelope` unchanged.

## Consequences

**Positive:**
- Works identically under main-webview and service-webview hosting — same reasoning as the buffered-envelope decision, since neither the outer nor inner hop uses a `Channel`.
- No new wire-message kind on either the outer (`js_run`/… ) or inner (js-engine `JsHostApi`) protocol — three new dispatch-table entries, not a protocol version bump.
- Natural, free backpressure at every layer: server ← read-ahead semaphore ← `net_fetch_read` ← guest `pull()` ← guest consumer.
- `net_fetch`/`web_fetch` (buffered) are completely untouched — this is additive, not a rewrite of the existing command. **Update:** true as originally landed, but a subsequent same-PR follow-up (`8d1f097`) removed the buffered `net_fetch` command and the guest-reachable `fetch` `JsHostApi` host method entirely, migrating `web_fetch` onto a `fetchBuffered` agent-worker helper (`src/agent/js-engine/net-host-api.ts`) that drains the streaming path (`net_fetch_open`/`net_fetch_read`/`net_fetch_abort`) instead of calling a separate buffered command. The host↔guest fetch bridge is now exactly `fetchOpen`/`fetchRead`/`fetchAbort` — no buffered sibling remains. See `docs/architecture/security.md` § "Network access" for the current state.

**Negative / accepted tradeoffs:**
- **One `net_fetch_read` round-trip per pull**, not a batch push. For a guest program consuming a response as fast as it arrives, this is one host call per ~256 KB coalesced slice — acceptable given the host-call path is already used this way for `fs.*` (many sequential calls), and avoids the asyncify-variant "second suspended host call" hazard noted in `AGENTS.md` (the sync-release QuickJS variant handles any number of *sequential* host calls fine; it's a second *concurrently pending* one that would be a problem, and pull-per-tick never has two `fetchRead`s in flight at once).
- **Streaming has no Rust-side total-size cap** (only the read-ahead buffer is bounded) — the 10 MB ceiling moved guest-side onto the buffered accessors (`BODY_BUFFER_CAP_BYTES` in `src/agent/js-engine/guest/messages.ts`), which reject past it rather than truncate. A raw `response.body` reader is genuinely uncapped, relying entirely on backpressure rather than a byte ceiling — a deliberate scope change from 2B's "always capped" model, documented in `docs/architecture/security.md`.
- **Request-body upload stays fully buffered.** This decision only streams the *response* leg; request bodies are still materialized to bytes guest-side before `net_fetch_open`. Streamed upload (`duplex: "half"`) remains out of scope — see the design spec § 10.
