# JavaScript `fetch` (Phase 2C — full WHATWG compliance) Follow-up Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans. Steps use checkbox (`- [ ]`) syntax.
>
> **Prerequisite:** [Phase 2B](2026-07-15-javascript-fetch-phase-2b.md) must be shipped and green (incl. Android). This plan extends 2B's guest classes and `net_fetch`; it does not replace them.

**Goal:** Take the 2B non-streaming `fetch` to full WHATWG Fetch compliance — streaming request/response bodies, `AbortSignal` network cancellation, `Blob`/`FormData` bodies, and full `redirect`/`mode`/`credentials` semantics — validated by the full applicable Web Platform Tests suite.

**Architecture:** The one structural change is the **host-call channel**: 2B's request/response deferred-promise bridge cannot carry a stream, so 2C introduces a **chunked, event-based streaming channel** for `net_fetch` (a `MessagePort`/`Channel`-style body stream, the same shape `llm_request` already uses for LLM SSE via Tauri's `Channel<LlmStreamEvent>`). Everything else layers on top of the 2B classes.

**Tech Stack:** Rust (`reqwest` streaming, `tauri::ipc::Channel`), TypeScript, QuickJS, plus small vendored ponyfills where they genuinely reduce surface: `fetch-blob` (Blob), `formdata-polyfill` (FormData) — evaluated per § "Library reuse" below.

**Spec:** [`../specs/2026-07-15-javascript-fetch-network-permissions-design.md`](../specs/2026-07-15-javascript-fetch-network-permissions-design.md) § 10.

## Global Constraints

- Inherits every 2B constraint (Rust-side enforcement, per-origin `network_fetch` approval, Android-mandatory verification).
- **Approval semantics must not regress:** streaming does not change *when* approval is checked — still per-origin, before the first byte, per redirect hop.
- Streaming must respect the same resource ceilings: the 10MB *buffered* cap becomes a *default* `response.arrayBuffer()/text()/json()` cap; a streamed `response.body` reader is uncapped but backpressured.
- The WPT subset trimmed in 2B (streaming/Blob/FormData members) is **re-enabled** here; `tests/wpt/README.md`'s "intentionally skipped" list must shrink to empty (or documented true-won't-fix).

---

## File Structure

- Modify `src-tauri/src/net_fetch.rs` — add `net_fetch_stream` (Channel-based) alongside the buffered `net_fetch`; keep both (small responses stay one-shot). Add `AbortId` registry + `net_fetch_abort` command.
- Modify `src/agent/js-engine/types.ts` — streaming wire messages (`JsFetchChunk`, `JsFetchAbort`); extend `JsHostApi` with a streaming `fetchStream`.
- Modify `src/js-engine-worker/entry.ts` + `src/agent/js-engine/manager.ts` — relay chunked body events (not just a single host result) and abort signals across the engine-worker ↔ agent-worker boundary.
- Modify `src/agent/js-engine/fetch-guest.ts` — `ReadableStream` (guest-side), `response.body`, `request.body`, `Blob`, `FormData`, `AbortController`/`AbortSignal` wiring, full `redirect`/`mode`/`credentials` handling.
- Modify `src/agent/js-engine/quickjs-engine.ts` — the host-call bridge gains a streaming variant (chunk callbacks feeding a guest `ReadableStream` controller) beyond the 2B one-shot deferred promise.
- Extend `tests/wpt/**` — re-enable streaming/Blob/FormData members; bump `tests/wpt/PINNED_COMMIT`.
- Extend Playwright + Android specs — streamed download, aborted mid-stream, redirect-mode matrix.

---

### Task 1: Streaming host channel (Rust)

**Files:** `src-tauri/src/net_fetch.rs`, `src-tauri/src/lib.rs`

**Interfaces:**
- Produces: `net_fetch_stream(store, req, on_event: Channel<NetFetchStreamEvent>) -> Result<(), String>` where
  `NetFetchStreamEvent = Headers { status, status_text, url, headers } | Chunk { data: Vec<u8> } | End | Error { message }` (mirrors `LlmStreamEvent`).
- Produces: an abort registry (`AbortRegistry` managed state) + `net_fetch_abort(id)` that drops the in-flight request.

- [ ] **Step 1: Failing Rust test** — approval still fires before the first `Headers` event; a registered abort id cancels the stream (assert the stream ends with an `Error`/early `End`). Reuse the 2B `origin_of`/approval tests unchanged.
- [ ] **Step 2: Run** `cd src-tauri && cargo test net_fetch` → FAIL.
- [ ] **Step 3: Implement** — same approval + redirect loop as 2B, but stream `resp.bytes_stream()` chunks over the `Channel` instead of buffering; register an `AbortHandle` under a request id so `net_fetch_abort` can cancel. Keep the buffered `net_fetch` for small/one-shot use.
- [ ] **Step 4: Register** both new commands in `lib.rs`; `manage(AbortRegistry::default())`.
- [ ] **Step 5: Run** `cargo test net_fetch && cargo check` → PASS.
- [ ] **Step 6: Commit** `feat(net): streaming net_fetch_stream + abort registry`.

---

### Task 2: Chunked relay across the engine-worker boundary

**Files:** `src/agent/js-engine/types.ts`, `src/js-engine-worker/entry.ts`, `src/agent/js-engine/manager.ts`

The 2B relay carries one `js_host_result` per `js_host_call`. Streaming needs many. Add `js_host_stream_chunk`/`js_host_stream_end`/`js_host_abort` wire messages and a per-call stream registry on both sides.

- [ ] **Step 1: Failing protocol test** — a `fetchStream` host call yields N chunk messages then an end, id-correlated; an abort message stops further chunks.
- [ ] **Step 2: Run** `npx vitest run tests/js-engine-protocol.test.ts` → FAIL.
- [ ] **Step 3: Implement** the new wire messages + `parseJsEngineWireMessage` cases + relay/dispatch on both sides.
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat(js-engine): chunked host-stream relay protocol`.

---

### Task 3: Guest `ReadableStream` + `response.body`/`request.body`

**Files:** `src/agent/js-engine/fetch-guest.ts`, `src/agent/js-engine/quickjs-engine.ts`

- [ ] **Step 1: Failing vitest** — `for await (const chunk of res.body)` (or `res.body.getReader()`) yields the streamed bytes in order; `res.text()` still works (consumes the stream to completion); mixing `.body` reads with `.text()` throws per spec.
- [ ] **Step 2: Run** → FAIL.
- [ ] **Step 3: Implement** a spec-subset `ReadableStream` (guest) fed by the chunk callbacks from Task 2's bridge; wire `Response.body`; make the 2B `Body` mixin consume the stream when a buffered accessor is called. Request bodies that are streams pipe up to the host as chunks.
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat(js-engine): guest ReadableStream and streaming bodies`.

---

### Task 4: `AbortSignal` network cancellation

**Files:** `src/agent/js-engine/fetch-guest.ts`, host-api + relay

- [ ] **Step 1: Failing test** — `fetch(url, { signal })` where `signal` aborts mid-stream rejects the pending read with an `AbortError` and fires `net_fetch_abort` (assert the host received the abort).
- [ ] **Step 2–4: Implement** guest `AbortController`/`AbortSignal`, thread the signal → relay abort → `net_fetch_abort`. Pre-aborted signal rejects synchronously per spec.
- [ ] **Step 5: Commit** `feat(js-engine): AbortSignal propagation to the network leg`.

---

### Task 5: `Blob` / `FormData` bodies

**Files:** `src/agent/js-engine/fetch-guest.ts` (+ possibly vendored ponyfills — see below)

- [ ] **Step 1: Failing test** — `fetch(url, { body: new FormData(...) })` sends `multipart/form-data` with the right boundary; `Blob` bodies send the right `Content-Type`; `response.blob()` returns a readable Blob.
- [ ] **Step 2–4: Implement.** Evaluate vendoring `fetch-blob`/`formdata-polyfill` vs hand-writing (§ "Library reuse"). Whichever is chosen, multipart serialization happens guest-side; the host still sees bytes.
- [ ] **Step 5: Commit** `feat(js-engine): Blob and FormData request/response bodies`.

---

### Task 6: Full `redirect` / `mode` / `credentials` semantics

**Files:** `src-tauri/src/net_fetch.rs`, `src/agent/js-engine/fetch-guest.ts`

- [ ] **Step 1: Failing tests** — `redirect: "manual"` returns an opaque-redirect response without following; `redirect: "error"` rejects; 301/302/303 rewrite POST→GET and strip the body per spec; `redirect: "follow"` still per-origin-approved.
- [ ] **Step 2–4: Implement** redirect-mode handling in Rust (the manual loop already exists from 2B — add mode branches + method rewriting) and surface `response.type`/`redirected` correctly guest-side. `mode`/`credentials` are recorded and reflected; note any that remain no-ops on a native (non-browser) transport with a rationale.
- [ ] **Step 5: Commit** `feat(net): full redirect-mode handling and method rewriting`.

---

### Task 7: Re-enable the full WPT suite

**Files:** `tests/wpt/**`, `tests/js-engine-fetch-wpt.test.ts`

- [ ] **Step 1** — restore the streaming/Blob/FormData members trimmed in 2B; add `fetch/api/basic/**` request/response-body files that don't need a live cross-origin server (or point them at the loopback fixture). Bump `tests/wpt/PINNED_COMMIT`.
- [ ] **Step 2** — run; drive `fetch-guest.ts` fixes to green. Any genuinely-unsupportable member (needs a real browser/service-worker) is documented as won't-fix in `tests/wpt/README.md` with the spec reason.
- [ ] **Step 3: Commit** `test(js-engine): full WPT fetch conformance`.

---

### Task 8: Playwright + Android streaming/abort E2E

**Files:** `tests/e2e/javascript-fetch-journey.spec.ts`, `tests/android/javascript-fetch.spec.ts`

- [ ] **Step 1** — E2E: streamed response consumed incrementally; aborted mid-stream surfaces `AbortError`; approval still per-origin (unchanged from 2B).
- [ ] **Step 2** — Android (MANDATORY): stream a body from the loopback fixture, abort mid-way, assert cancellation reached Rust. Run `npm run test:android:bash` + the spec.
- [ ] **Step 3: Commit** `test: streaming + abort E2E and Android coverage`.

---

### Task 9: Docs

- [ ] Update `docs/architecture/security.md` (streaming path still gated identically; abort semantics), the js-tool spec (Phase 3 network fully delivered), and the tool description in `js-tool.ts` (remove the "no streaming" caveat). Commit `docs: net_fetch streaming + full fetch compliance`.

---

## Library reuse (recorded so it isn't re-litigated)

2B deliberately hand-wrote the classes because no polyfill fits a bare QuickJS guest with a custom transport (design spec § 8). 2C's *new* surface (`Blob`, `FormData`, `ReadableStream`) is where small, focused ponyfills *may* reduce bespoke code:
- `fetch-blob` (Blob), `formdata-polyfill` (FormData) — self-contained, transport-agnostic; candidates for vendoring **if** they run under QuickJS with only the codecs 2B already ships (no Node/DOM deps). Evaluate in Task 5; hand-write if they drag in `Buffer`/streams we'd otherwise avoid.
- `ReadableStream` — hand-write a spec-subset (Task 3); the full `web-streams-polyfill` is heavier than the reader/controller subset fetch needs.

The decision rule is unchanged from 2B: reuse only what runs on the existing guest primitives without expanding the sandbox surface; otherwise hand-write and lean on WPT for the compliance guarantee.

## Self-Review

- Every 2B "known limitation" (design spec § 10) maps to a task: streaming → 1–3, AbortSignal → 4, Blob/FormData → 5, redirect/mode/credentials → 6. ✅
- Approval invariant preserved across all tasks (Global Constraints). ✅
- WPT is the compliance backbone (Task 7), carried from 2B. ✅
- The separately-deferrable `settings.json` static allowlist (design decision 4) is **not** in this plan — it's an independent enhancement, not a compliance item.

## Execution Handoff

Sequence after 2B ships. Subagent-driven recommended. Do not report DONE until Task 8 (Android streaming/abort) is green.
