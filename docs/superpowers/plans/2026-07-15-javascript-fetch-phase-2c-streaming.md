# JavaScript `fetch` (Phase 2C — full WHATWG compliance) Follow-up Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans. Steps use checkbox (`- [ ]`) syntax.
>
> **Prerequisite:** [Phase 2B](2026-07-15-javascript-fetch-phase-2b.md) is shipped and green (incl. Android), and the [binary-bridge refactor](2026-07-19-binary-bridge-fs-fetch.md) has landed on top of it (`net_fetch` now speaks the base64-free binary envelope). This plan extends both; it does not replace them.

**Goal:** Take the 2B non-streaming `fetch` to full WHATWG Fetch compliance — streaming request/response bodies, `AbortSignal` network cancellation, `Blob`/`FormData` bodies, and full `redirect`/`mode`/`credentials` semantics — validated by the full applicable Web Platform Tests suite.

**Architecture — pull-based streaming (decided 2026-07-20).** 2B's `fetch` host call is a single request→response round-trip whose body is a fully-buffered `Uint8Array`. Streaming needs the response body to arrive incrementally. We deliver that with a **pull-based streaming primitive** rather than a push channel:

- Rust gains three commands — `net_fetch_open` (approval + redirect + headers, then start a background read-ahead), `net_fetch_read` (await/return the next coalesced slice, or EOF), `net_fetch_abort` (drop the stream) — all over the **existing binary-envelope request/response path** (`invoke_body_bytes` / `encode_envelope`). No `tauri::ipc::Channel`.
- A guest `ReadableStream` backs `response.body`; its underlying-source `pull(controller)` performs exactly one `net_fetch_read` host call per demand tick — pure WHATWG backpressure, no polling.
- **Read-ahead decouples socket throughput from guest pull latency.** `net_fetch_open` spawns a Tokio task that eagerly drains `resp.bytes_stream()` into a **bounded** in-Rust buffer (backpressuring the *server* when full); `net_fetch_read` returns coalesced bytes from that buffer. So the network runs at full speed into a bounded buffer while the guest pulls at its own cadence, and every layer stays backpressured.

**Why pull, not a `Channel` (recorded so it isn't re-litigated):** `net_fetch`'s guest caller sits two worker-hops deep (QuickJS engine worker → agent worker → main-thread `worker-tauri-proxy`). A `Channel<InvokeResponseBody>` would still need a **new chunked relay protocol** across the inner js-engine boundary (which has no `Channel` support) plus a push-fed guest controller and a ≥1024-byte-per-chunk constraint to stay off Tauri's number-array eval path. The pull model reuses the **existing** one-call-one-result host bridge (no new wire protocol, no asyncify hazard — see AGENTS.md), reuses the **existing** binary envelope (no base64/number-array regression — the whole point of the 2B→binary-bridge refactor), and gets backpressure for free. `llm_request`'s `Channel` design is left as-is: it crosses only the Channel-capable agent↔main hop, is latency-critical SSE where push is the right fit, and is not the source of the complexity pull avoids. See "Out of scope" for the possible future consolidation.

**Tech Stack:** Rust (`reqwest` `bytes_stream`, `tokio` mpsc + `spawn` + `time::timeout`), TypeScript, QuickJS, plus small vendored ponyfills where they genuinely reduce surface: `fetch-blob` (Blob), `formdata-polyfill` (FormData) — evaluated per § "Library reuse" below.

**Spec:** [`../specs/2026-07-15-javascript-fetch-network-permissions-design.md`](../specs/2026-07-15-javascript-fetch-network-permissions-design.md) § 10.

## Current-code orientation (read before Task 1 — the 2B plan's file map is stale)

The 2B→binary-bridge refactor moved things. What actually exists on `main` today:

- **`src-tauri/src/net_fetch.rs`** — `net_fetch(store, request: ipc::Request) -> Result<ipc::Response, String>`. Body in via `binary_envelope::invoke_body_bytes` + `decode_envelope` (`NetFetchMeta` + raw payload). Body out via `encode_envelope(meta_json, buf)`. **A manual redirect loop already exists** (`reqwest::redirect::Policy::none()`, `MAX_REDIRECTS = 20`), re-checking `store.check(ApprovalScope{action:"network_fetch", target: origin_of(url)})` at **every** hop; a miss returns the verbatim `NeedsApproval:<token>:network_fetch:<origin>` string that drives the approval-sheet replay. It **already drains `resp.bytes_stream()`** — but only to accumulate one `Vec<u8>` under `NET_FETCH_BODY_CAP_BYTES = 10MB`, setting `truncated`. Two `NOTE` comments already flag the 2C-deferred redirect gaps (no 301/302/303 POST→GET rewrite; non-idempotent replay-after-approval). **Keep `net_fetch` as-is** — `web_fetch` still consumes it (buffered, follow-only). The streaming commands are *additive*.
- **`llm_request.rs`** — the `Channel<LlmStreamEvent>` template. We are *not* mirroring it (see architecture note); it is only referenced for how `worker-tauri-proxy` relays Channels, which pull does not need.
- **The guest fetch surface is a directory, not `fetch-guest.ts`.** It lives in `src/agent/js-engine/guest/`: `entry.ts` (`fetch()` entry + globalThis install), `messages.ts` (`Request`, `Response`, `installBody` mixin — bodies are fully buffered `_bytes: Uint8Array`, no streams), `headers.ts` (`Headers`), `host-call.ts` (`hostCall()` + `toTightArrayBuffer`), `codecs.ts` (utf8), `fs.ts` (unrelated). Bundled to one IIFE via the esbuild `?guest` Vite plugin, injected as `FETCH_GUEST_SOURCE` in `quickjs-engine.ts`. **None** of `ReadableStream`/`Blob`/`FormData`/`AbortController`/`AbortSignal`/`redirect`-mode exist yet.
- **`JsHostApi` (`src/agent/js-engine/types.ts`)** — `fetch(req: JsFetchRequestMeta, body?: Uint8Array): Promise<JsFetchResult>` (one call → one result). Wire protocol is `js_run`/`js_result`/`js_stream`(console)/`js_host_call`/`js_host_result`/`js_abort`(whole-run). **No per-host-call streaming or per-call abort exists** — and the pull model does **not** add any: `fetchOpen`/`fetchRead`/`fetchAbort` are ordinary one-call-one-result `JsHostApi` methods riding the existing `js_host_call`/`js_host_result` pair.
- **The host-call bridge (`quickjs-engine.ts` `installGlobals`)** — the deferred-promise pattern (`ctx.newFunction` + `ctx.newPromise(nativePromise)`), one settlement per call, optional binary `body: ArrayBuffer` in the result. `invokeHostMethod` is the dispatch table (add the three new methods there). **Do not** use the asyncify variant (AGENTS.md). The pull model needs no bridge change beyond three new dispatch entries — every `fetchRead` is just another ordinary deferred-promise call, which this bridge already does safely in sequence (the `fs` surface already makes many sequential calls).
- **Binary transport helpers** — `wrapBinaryInvokeBody`/`invokeResultToBytes` (`src/lib/binary-envelope.ts`), `invoke_body_bytes`/`encode_envelope`/`decode_envelope` (`src-tauri/src/binary_envelope.rs`), `wrapServiceInvokeArgs` (`src/agent/service-tauri-internals.ts`). The new commands use these exactly like `net_fetch`/`fs_*_bytes` do — request meta+body in one envelope, response meta+payload in one envelope. The foreground-service JNI hop stays string-only (base64 via `InvokeResponseBody::Raw`) and is handled by these helpers already.
- **Existing specs to migrate (not just add to):** `tests/e2e/javascript-fetch-journey.spec.ts` (+ its `tauri-mock` `net_fetch` handler) and `tests/android/javascript-fetch.spec.ts` assert against `net_fetch`. Once guest `fetch()` routes through `net_fetch_open`/`read`/`abort`, these mocks/assertions must move to the new commands while preserving the exact approval contract.

## Global Constraints

- Inherits every 2B constraint (Rust-side enforcement, per-origin `network_fetch` approval, Android-mandatory verification).
- **Approval semantics must not regress:** streaming does not change *when* approval is checked — still per-origin, **before the first byte**, per redirect hop, and the miss still returns the verbatim `NeedsApproval:<token>:network_fetch:<origin>` string so the existing approval-sheet replay flow is unchanged. `net_fetch_open` must not spawn the read-ahead task or send any request body before approval passes.
- **Backpressure is mandatory and bounded at every layer.** The read-ahead buffer is capped (`STREAM_READAHEAD_CAP_BYTES`, default 1 MB) — a slow guest backpressures the server, it does not let Rust buffer an unbounded download. A stalled server cannot hang a read forever: `net_fetch_read` bounds the wait with `tokio::time::timeout` (`STREAM_READ_IDLE_TIMEOUT`).
- Streaming must respect the same resource ceilings: the 10 MB *buffered* cap becomes a *default* cap on the **buffered accessors** (`response.arrayBuffer()/text()/json()/blob()` reject past `NET_FETCH_BODY_CAP_BYTES`); a streamed `response.body` reader is **uncapped but backpressured**.
- **Fail fast:** a stream error (network drop, timeout, decode error) surfaces as an `Err` from `net_fetch_read`, which the guest turns into a `TypeError` on the pending read — never a silent truncation or a hang.
- The `net_fetch` buffered command and its `web_fetch` consumer are **untouched** by this plan.
- The WPT subset trimmed in 2B (streaming/Blob/FormData members) is **re-enabled** here; `tests/wpt/README.md`'s documented trims must shrink to only the permanently-out-of-scope items (browser/CORS/service-worker/duplex), with each remaining trim carrying its spec reason.

---

## File Structure

- Modify `src-tauri/src/net_fetch.rs` — add `net_fetch_open` / `net_fetch_read` / `net_fetch_abort` + a `StreamRegistry` managed-state type (bounded read-ahead per stream id). Factor the shared request-build + approval + redirect logic so both `net_fetch` (buffered) and `net_fetch_open` (streaming) use it. Keep buffered `net_fetch`.
- Modify `src-tauri/src/lib.rs` — register the three commands; `manage(StreamRegistry::default())`.
- Modify `src/agent/js-engine/types.ts` — replace the single `fetch` host method with `fetchOpen` / `fetchRead` / `fetchAbort`; add their meta/result types (`JsFetchOpenResult { streamId; meta }`, `JsFetchReadResult { chunk: Uint8Array; done: boolean }`). **No new wire-message kinds.**
- Modify `src/agent/js-engine/manager.ts`, `src/js-engine-worker/entry.ts`, `src/agent/js-engine/quickjs-engine.ts` (`invokeHostMethod` dispatch) — wire the three new methods through the existing one-call-one-result relay + bridge.
- Modify `src/agent/js-engine/guest/entry.ts` + `guest/messages.ts` — guest `ReadableStream`, `response.body`/`request.body`, the `Body` mixin backed by the stream, `AbortController`/`AbortSignal` wiring, `Blob`, `FormData`, full `redirect`/`mode`/`credentials` surfacing. Add `guest/streams.ts` (ReadableStream subset), `guest/abort.ts` (AbortController/Signal), `guest/blob.ts` + `guest/formdata.ts` as needed.
- Extend `tests/wpt/**` — re-enable streaming/Blob/FormData members; bump `tests/wpt/PINNED_COMMIT`.
- Migrate + extend Playwright + Android specs — streamed download, aborted mid-stream, redirect-mode matrix; move existing specs onto the new commands.

---

### Task 1: Streaming host commands + read-ahead (Rust)

**Files:** `src-tauri/src/net_fetch.rs`, `src-tauri/src/lib.rs`

**Interfaces (all over the binary envelope, mirroring `net_fetch`'s `invoke_body_bytes`/`encode_envelope`):**
- `net_fetch_open(store, registry, request: ipc::Request) -> Result<ipc::Response, String>` — decode `NetFetchMeta` + optional request body; run the **shared** approval + redirect loop (extracted from `net_fetch`); on the final response, allocate a `u64` stream id, spawn the read-ahead task, register it, and return an envelope whose meta is `NetFetchOpenMeta { streamId, status, statusText, url, redirected, responseType, headers }` with **no payload**.
- `net_fetch_read(registry, request: ipc::Request) -> Result<ipc::Response, String>` — meta in = `{ streamId, maxBytes }`; await the next slice from that stream's buffer (coalescing available chunks up to `maxBytes`, default `STREAM_READ_COALESCE_BYTES = 256 KB`), bounded by `tokio::time::timeout(STREAM_READ_IDLE_TIMEOUT, …)`; return an envelope `{ meta: { done: bool }, payload: bytes }`. On EOF return `done: true` with empty payload and drop the entry; on stream/timeout error return `Err(message)`.
- `net_fetch_abort(registry, request: ipc::Request) -> Result<(), String>` — meta in = `{ streamId }`; remove the entry, `handle.abort()` the read-ahead task, drop the receiver (closes the reqwest body/connection). Unknown id is a no-op success (abort is idempotent).

**Read-ahead mechanics:** per stream, a `tokio::sync::mpsc::channel::<Result<Bytes, String>>(N)` whose bounded capacity enforces `STREAM_READAHEAD_CAP_BYTES`; a spawned task loops `resp.bytes_stream().next().await`, `send`-ing chunks (the bounded `send().await` is the server-facing backpressure), an `Err(_)` on stream error, then closing on EOF. `StreamRegistry = Mutex<HashMap<u64, StreamEntry>>` where `StreamEntry { rx: Mutex<Receiver>, task: AbortHandle }`; lock the outer map only to look up/insert/remove, never across an `await` on the receiver, so concurrent streams progress independently.

- [ ] **Step 1: Failing Rust tests** — (a) approval still fires **before** any read-ahead/first byte on `net_fetch_open` (reuse the 2B `origin_of`/approval tests unchanged, retargeted); (b) a full open→read→read→EOF cycle reassembles the exact body in order; (c) `net_fetch_abort` mid-stream causes the next `net_fetch_read` to error/EOF and drops the entry; (d) the read-ahead buffer is bounded (a producer faster than the consumer does not grow unboundedly — assert via a small `STREAM_READAHEAD_CAP_BYTES` in the test); (e) `net_fetch_read` on a stalled stream returns a timeout `Err`, not a hang.
- [ ] **Step 2: Run** `cd src-tauri && cargo test net_fetch` → FAIL.
- [ ] **Step 3: Implement** — extract the shared approval+redirect+request-build helper; add the three commands + `StreamRegistry` + read-ahead task + the three named constants. Keep buffered `net_fetch` calling the shared helper.
- [ ] **Step 4: Register** all three commands in `lib.rs`; `manage(StreamRegistry::default())`.
- [ ] **Step 5: Run** `cargo test net_fetch && cargo check` → PASS.
- [ ] **Step 6: Commit** `feat(net): pull-based net_fetch_open/read/abort with bounded read-ahead`.

---

### Task 2: Host-API + relay plumbing for the three streaming methods

**Files:** `src/agent/js-engine/types.ts`, `src/agent/js-engine/manager.ts`, `src/js-engine-worker/entry.ts`, `src/agent/js-engine/quickjs-engine.ts`

No new wire protocol — this is the one-call-one-result path extended by three methods. Replace `JsHostApi.fetch` with `fetchOpen`/`fetchRead`/`fetchAbort`; add their types; add the agent-worker-side implementations (invoke `net_fetch_open`/`read`/`abort` via the Tauri host, envelope-encode meta+body, normalize results with `invokeResultToBytes`); add the three names to `entry.ts`'s `createRelayHostApi` and to `quickjs-engine.ts`'s `invokeHostMethod` dispatch table.

- [ ] **Step 1: Failing protocol test** (`tests/js-engine-protocol.test.ts` or the host-call unit test) — a `fetchOpen` then N `fetchRead` calls then a `fetchAbort` each round-trip as independent id-correlated `js_host_call`/`js_host_result` pairs, binary body preserved byte-exact through the bridge.
- [ ] **Step 2: Run** the targeted vitest → FAIL.
- [ ] **Step 3: Implement** the type changes + agent-worker host impls + relay/dispatch entries.
- [ ] **Step 4: Run** → PASS. Also `npm run build` (types) → PASS.
- [ ] **Step 5: Commit** `feat(js-engine): fetchOpen/read/abort host methods over the existing bridge`.

---

### Task 3: Guest `ReadableStream` + `response.body` + streamed `Body` mixin

**Files:** `src/agent/js-engine/guest/streams.ts` (new), `guest/messages.ts`, `guest/entry.ts`

- [ ] **Step 1: Failing vitest** — `for await (const chunk of res.body)` (and `res.body.getReader()`) yields the streamed bytes in order; `res.text()`/`.arrayBuffer()` still work (consume the stream to completion, enforce the 10 MB buffered cap); reading `.body` then calling `.text()` (or vice-versa) throws per spec (`bodyUsed`); `res.body.cancel()` calls `fetchAbort`.
- [ ] **Step 2: Run** → FAIL.
- [ ] **Step 3: Implement** a spec-subset guest `ReadableStream` (default reader: `getReader`/`read`/`releaseLock`/`cancel`, async iterator, `locked`; no `tee`/BYOB) whose underlying source `pull(controller)` does one `hostCall("fetchRead", [streamId, MAX])` → `enqueue`/`close`, and `cancel()` does `hostCall("fetchAbort", [streamId])`. `fetch()` (`guest/entry.ts`) now calls `fetchOpen`, builds the stream from `streamId`, and constructs the `Response` around it. Rework `installBody` so the buffered accessors drain the stream (respecting the cap) and `.body` returns it, with correct `bodyUsed`/one-consumer semantics. Request bodies stay **fully materialized to bytes guest-side** (string/`Uint8Array`/Blob/FormData → bytes) and passed to `fetchOpen` — streamed *upload* (`duplex`) is out of scope (matches the WPT trim).
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat(js-engine): guest ReadableStream and streamed response bodies`.

---

### Task 4: `AbortSignal` network cancellation

**Files:** `src/agent/js-engine/guest/abort.ts` (new), `guest/entry.ts`, `guest/messages.ts`

- [ ] **Step 1: Failing test** — `fetch(url, { signal })` where `signal` aborts mid-stream rejects the pending read with an `AbortError` (`e.name === "AbortError"`) and calls `fetchAbort` (assert the host received it); a **pre-aborted** signal rejects `fetch()` synchronously/immediately per spec; `signal.addEventListener("abort", …)` fires.
- [ ] **Step 2–4: Implement** guest `AbortController`/`AbortSignal` (+ `AbortSignal.abort()`/`timeout()` if cheap), thread the signal through `fetch()` → on abort, `hostCall("fetchAbort", [streamId])` and reject in-flight `read()`s with `AbortError`. Wire the signal to the guest `ReadableStream` cancel path too.
- [ ] **Step 5: Commit** `feat(js-engine): AbortSignal propagation to the network leg`.

---

### Task 5: `Blob` / `FormData` bodies

**Files:** `src/agent/js-engine/guest/blob.ts` + `guest/formdata.ts` (new or vendored), `guest/messages.ts`

- [ ] **Step 1: Failing test** — `fetch(url, { body: new FormData(...) })` sends `multipart/form-data` with the right boundary and parts; a `Blob` body sends the right `Content-Type`; `response.blob()` returns a readable `Blob` with correct `.type`/`.size`/`.arrayBuffer()`/`.text()`.
- [ ] **Step 2–4: Implement.** Evaluate vendoring `fetch-blob`/`formdata-polyfill` vs hand-writing (§ "Library reuse"). Multipart serialization happens **guest-side** → bytes → `fetchOpen` body; the host still sees only bytes. `response.blob()` consumes the response stream into a `Blob` (respecting the cap).
- [ ] **Step 5: Commit** `feat(js-engine): Blob and FormData request/response bodies`.

---

### Task 6: Full `redirect` / `mode` / `credentials` semantics

**Files:** `src-tauri/src/net_fetch.rs` (shared redirect helper), `src/agent/js-engine/guest/entry.ts` + `guest/messages.ts`

- [ ] **Step 1: Failing tests** — Rust: `redirect: "manual"` returns an opaque-redirect response (`type: "opaqueredirect"`, status 0) without following; `redirect: "error"` errors; 301/302/303 rewrite POST→GET and strip the request body per spec; `redirect: "follow"` still per-origin-approved at each hop. Guest: `response.type`/`response.redirected`/`response.url` reflect the outcome.
- [ ] **Step 2–4: Implement** the redirect-mode branches + method rewriting in the **shared** redirect helper (the manual loop already exists — this resolves the two `NOTE`s currently in `net_fetch.rs`). Thread the guest `redirect` option through `NetFetchMeta` → the helper. `mode`/`credentials` are recorded and reflected on the response where meaningful; document any that stay no-ops on a native (non-browser, no same-origin/CORS concept) transport with the spec rationale, rather than pretending to enforce them.
- [ ] **Step 5: Commit** `feat(net): full redirect-mode handling and method rewriting`.

---

### Task 7: Re-enable the full applicable WPT suite

**Files:** `tests/wpt/**`, `tests/js-engine-fetch-wpt.test.ts`

- [ ] **Step 1** — restore the streaming/Blob/FormData members trimmed in 2B (`response-consume-empty` Blob/FormData paths, `response-init-001` `body` default, `request-structure` `blob`/`formData`/`redirect` members, etc.); add `fetch/api/basic/**` request/response-body + redirect files that don't need a live cross-origin server (point them at the loopback fixture). Bump `tests/wpt/PINNED_COMMIT`.
- [ ] **Step 2** — run `npx vitest run tests/js-engine-fetch-wpt.test.ts`; drive `guest/*` fixes to green. Any genuinely-unsupportable member (needs a real browser / service worker / CORS / duplex upload) is documented as won't-fix in `tests/wpt/README.md` with its spec reason. The "deferred to 2C" trims must be gone.
- [ ] **Step 3: Commit** `test(js-engine): full WPT fetch conformance`.

---

### Task 8: Migrate + extend Playwright + Android streaming/abort E2E

**Files:** `tests/e2e/javascript-fetch-journey.spec.ts` (+ `tests/e2e/fixtures/tauri-mock.ts`), `tests/android/javascript-fetch.spec.ts`

- [ ] **Step 1 — migrate:** move the existing E2E `tauri-mock` `net_fetch` handler and journey assertions onto `net_fetch_open`/`read`/`abort`, preserving the exact per-origin approval contract (the mock must still emit `NeedsApproval:<token>:network_fetch:<origin>` from `net_fetch_open` before the first read). Existing non-streaming journeys stay green.
- [ ] **Step 2 — extend E2E:** streamed response consumed incrementally via `res.body.getReader()`; aborted mid-stream surfaces `AbortError`; `Blob`/`FormData` round-trip.
- [ ] **Step 3 — Android (MANDATORY):** migrate the four existing `net_fetch` specs to the new commands, then add: stream a body from the loopback fixture and read it incrementally; abort mid-stream and assert cancellation reached Rust (the stream entry is dropped / a follow-up read fails); byte-exact large streamed download vs a Node-side `fetch` of the same URL. Run `npm run test:android` (or the targeted `tests/android/javascript-fetch.spec.ts`).
- [ ] **Step 4: Commit** `test: streaming + abort E2E and Android coverage`.

---

### Task 9: Docs

- [ ] Update `docs/architecture/security.md` (streaming path gated identically — approval before first byte, per hop; abort semantics; bounded read-ahead), the js-tool spec (Phase 3 network fully delivered), and the tool description in `js-tool.ts` (remove the "Response bodies are buffered (10MB cap) — no streaming" caveat; describe streaming + the buffered-accessor cap). Record the pull-vs-Channel decision and the `net_fetch_open`/`read`/`abort` contract in `docs/architecture/` (or a new `docs/superpowers/decisions/` entry). Commit `docs: net_fetch streaming + full fetch compliance`.

---

## Library reuse (recorded so it isn't re-litigated)

2B deliberately hand-wrote the classes because no polyfill fits a bare QuickJS guest with a custom transport (design spec § 8). 2C's *new* surface (`Blob`, `FormData`, `ReadableStream`) is where small, focused ponyfills *may* reduce bespoke code:
- `fetch-blob` (Blob), `formdata-polyfill` (FormData) — self-contained, transport-agnostic; candidates for vendoring **if** they run under QuickJS with only the codecs 2B already ships (no Node/DOM deps). Evaluate in Task 5; hand-write if they drag in `Buffer`/streams we'd otherwise avoid.
- `ReadableStream` — hand-write a spec-subset (Task 3); the full `web-streams-polyfill` is heavier than the reader/controller subset fetch needs, and our stream is fed by a single pull source.

The decision rule is unchanged from 2B: reuse only what runs on the existing guest primitives without expanding the sandbox surface; otherwise hand-write and lean on WPT for the compliance guarantee.

## Out of scope (deliberately deferred)

- **Streamed request-body *upload* (`duplex: "half"`)** — request bodies are materialized to bytes guest-side. Matches the permanent WPT trim; revisit only if a real use case appears.
- **`llm_request` → pull consolidation.** `llm_request` keeps its `Channel<LlmStreamEvent>` design (latency-critical SSE, single Channel-capable hop). Once this pull primitive is proven, a *future* HTTP-layer refactor could re-express `llm_request` on top of a shared streaming core — tracked here, not done in 2C.
- **`settings.json` static allowlist** (design decision 4) — an independent enhancement, not a compliance item.

## Self-Review

- Every 2B "known limitation" (design spec § 10) maps to a task: streaming → 1–3, AbortSignal → 4, Blob/FormData → 5, redirect/mode/credentials → 6. ✅
- Transport reflects current code (binary envelope, guest `guest/` dir, existing redirect loop + `NOTE`s) — not the stale 2B file map. ✅
- Approval invariant preserved across all tasks; read-ahead is bounded and time-bounded (Global Constraints). ✅
- WPT is the compliance backbone (Task 7), carried from 2B. ✅
- Existing E2E/Android specs are **migrated**, not just supplemented (Task 8). ✅

## Execution Handoff

Sequence after this refresh. Subagent-driven recommended. Do not report DONE until Task 8 (Android streaming/abort) is green — Android verification is mandatory (worker-side + Rust changes).
