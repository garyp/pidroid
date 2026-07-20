# JavaScript Tool `fetch` + Network Permissions — Design Spec

**Date:** 2026-07-15
**Status:** Delivered — both plans shipped (2026-07-20). Phase 3 / 2C network access is fully delivered: streaming `response.body`, `AbortSignal` network cancel, `Blob`/`FormData` bodies, and full `redirect` mode handling are all in `main`. See `docs/architecture/security.md` § "Network access" for the enforcement-level description and [`../decisions/2026-07-20-js-fetch-pull-streaming.md`](../decisions/2026-07-20-js-fetch-pull-streaming.md) for the streaming transport decision.
**Related plans:**
- [`../plans/2026-07-15-javascript-fetch-phase-2b.md`](../plans/2026-07-15-javascript-fetch-phase-2b.md) — non-streaming, spec-aligned `fetch` (shipped first).
- [`../plans/2026-07-15-javascript-fetch-phase-2c-streaming.md`](../plans/2026-07-15-javascript-fetch-phase-2c-streaming.md) — full WHATWG compliance (streaming, `AbortSignal`, `Blob`/`FormData`, redirect modes) — shipped.

**Related docs:** [`../../../architecture/security.md`](../../architecture/security.md) (Rust-side enforcement), the JavaScript tool design spec [`2026-07-14-javascript-tool-design.md`](2026-07-14-javascript-tool-design.md) (§ Phasing names this as "Phase 3 — network host API routed through Rust").

---

## 1. Goal

Give guest code in the `javascript` tool a `fetch()` implementation that tracks the [WHATWG Fetch Standard](https://fetch.spec.whatwg.org/) as closely as a non-streaming implementation can, where **every outbound network request routes through Rust and is gated by a per-origin user permission prompt**. The permission layer reuses the existing generic `ApprovalStore` — the same `request → grant → check` machinery that gates filesystem writes.

Full WHATWG compliance (streaming bodies, `AbortSignal` network cancel, `Blob`/`FormData` bodies, full `redirect`/`mode`/`credentials` semantics) is the explicit end state; it is delivered in a second phase (2C) so the useful subset (2B) ships independently.

## 2. Decisions (locked)

These were chosen deliberately; each is called out so a future reader knows they were considered, not defaulted into.

| # | Decision | Choice | Rationale |
|---|---|---|---|
| 1 | **Prompt cadence** | Per-origin, remembered via `ApprovalStore` (`Once` / `Session` / `Project`) | Satisfies "all requests go through permission prompts" — every *new* origin prompts — without making agent loops that hit one host repeatedly unusable. Zero new approval machinery. |
| 2 | **Guest surface** | 2B: WHATWG-*aligned* `fetch`/`Headers`/`Request`/`Response`, non-streaming, hand-written. 2C: full compliance. | No bundleable library fits a bare QuickJS guest (see § 8). Hand-written classes are a bounded ~few-hundred lines and carry forward into 2C. |
| 3 | **Permission target** | Origin (`scheme://host[:port]`, WHATWG serialization) | Tighter than host-only: a scheme downgrade or port change re-prompts. Still usable — one grant covers all paths/methods on the origin. |
| 4 | **Static allowlist** | Prompts only for v1 | Keeps 2B scope tight (no `settings.json` schema change / persistence-cycle tests). A `network.allowedHosts` setting is a clean later addition (`ApprovalStore.auto_grant` per listed origin, exactly like the `exports` auto-grant). |

## 3. Threat model fit

`fetch` hands the agent a general outbound-network primitive on a personal device — the highest-value capability to gate. The design keeps enforcement where the existing security model puts it:

- **Enforcement is in Rust, not JS.** The origin is parsed and the approval checked inside the `net_fetch` Tauri command. A compromised guest, extension, or renderer cannot reach the network another way: CSP `connect-src 'self'` blocks direct `fetch`/XHR/WebSocket from the WebView, so a Tauri command (IPC, which CSP does not govern) is the only path out — and that command always checks approval.
- **The JS-side gate is UX only.** As with `gateToolDef`, the JS layer surfaces the dialog; the Rust `check` is what actually blocks the request.

## 4. Architecture & data flow

```
guest: fetch(input, init)                              [engine worker, QuickJS]
  │  Response-building glue (Headers/Request/Response) is guest-side
  ▼
__pidroid_host_call("fetch", [reqInit])                deferred-promise host bridge
  │  relayed engine-worker → agent-worker as js_host_call
  ▼
JsHostApi.fetch(reqInit)                               [agent worker]
  │  withApproval(() => invoke("net_fetch", { req }), () => server.requestUI(...))
  ▼
net_fetch(req)                                         [Rust — the security boundary]
  │  1. parse URL; reject non-http(s) schemes → error → guest TypeError
  │  2. origin = Url::origin().ascii_serialization()
  │  3. ApprovalStore.check("network_fetch", origin)
  │        └─ Err("NeedsApproval:token:network_fetch:<origin>") if not granted
  │  4. reqwest (rustls); redirects handled manually, re-checking approval per new origin
  │  5. buffer body up to NET_FETCH_BODY_CAP_BYTES (truncated flag if exceeded)
  ▼
NetFetchResponse { status, status_text, url, headers: [[k,v]...], body_base64, truncated }
  │
  ▼
guest reconstructs `Response`; .text()/.json()/.arrayBuffer() read the buffered body
```

**On `NeedsApproval`:** `withApproval` (existing helper in `pi-rpc-server.ts`) catches the error, calls `requestUI("request_platform_approval", …)`, which surfaces the existing platform-approval sheet, records the user's `Once`/`Session`/`Project` choice, and grants the token in Rust. The call then replays and `check` returns `Ok`. This is byte-for-byte the FS-write approval flow — no new dialog, no new grant path.

## 5. Component responsibilities

| Unit | File | Responsibility |
|---|---|---|
| `net_fetch` command | `src-tauri/src/net_fetch.rs` (new) | Parse URL, reject bad schemes, compute origin, `ApprovalStore.check`, perform the request via `reqwest`, follow redirects with per-origin re-check, buffer + cap the body, return `NetFetchResponse`. Owns all network + enforcement. |
| Host method | `src/agent/js-engine/net-host-api.ts` (new) | `createNetHostApi(invoke, requestUI)`: wrap `invoke("net_fetch", …)` in `withApproval` so a `NeedsApproval` surfaces the dialog and replays. Maps the guest-facing request-init object to the command payload. |
| Guest classes | `src/agent/js-engine/fetch-guest.ts` (new) | The injected guest-side source: `Headers`, `Request`, `Response`, top-level `fetch`, and compact base64/UTF-8 codecs. Data-holders + a `bodyUsed` state machine over a buffered body. No transport of its own — it calls `__pidroid_host_call("fetch", …)`. |
| Wire types | `src/agent/js-engine/types.ts` | Add `fetch` to `JsHostApi`; add `JsFetchRequest`/`JsFetchResponse` shapes. |
| Engine glue | `src/agent/js-engine/quickjs-engine.ts` | `invokeHostMethod` `fetch` case; inject `fetch-guest.ts`'s source alongside the existing `console`/`fs` setup. |
| Relay | `src/js-engine-worker/entry.ts` | Add `fetch` to the enumerated relay host API (it is not a `Proxy`). |
| Worker wiring | `src/agent/worker.ts` | Compose fs + net host APIs into the `JsEngineManager` host; thread a lazy `() => server.requestUI(...)` (server is assigned after the manager is built — mirror the existing `ui.confirm` lazy pattern). |
| Approval label | `src/agent/pi-rpc-server.ts` | `describeAction` `network_fetch` case → `Allow agent to make network requests to: {origin}`. |
| Tool description | `src/agent/js-tool.ts` | Document `fetch`; remove the "Not available: fetch" sentence. |

No `capabilities/default.json` change: app commands registered via `generate_handler!` are covered by `core:default` (the existing `fs_write_file`, `llm_request`, etc. have no capability entries).

## 6. Guest surface (2B)

`fetch(input, init) → Promise<Response>` where `input` is a URL string or a `Request`.

**Classes (WHATWG-aligned):**
- **`Headers`** — case-insensitive; `get`/`set`/`has`/`append`/`delete`/`forEach`; iterable (`entries`/`keys`/`values`/`Symbol.iterator`); combine on `append` (`", "`-joined) per spec.
- **`Request`** — `url`, `method` (normalized/upper-cased for the known set), `headers`, `body` accessors, `clone()`.
- **`Response`** — `status`, `statusText`, `ok`, `headers`, `url`, `redirected`, `type`, `bodyUsed`; `text()`/`json()`/`arrayBuffer()`; single-use body (second consume throws `TypeError`). Static `Response.json(data, init)` and `Response.error()`.

**Spec behaviors deliberately kept:**
- HTTP error statuses (4xx/5xx) **resolve** with `ok:false`; only transport failures (DNS/TLS/connection) and non-http(s) schemes **reject** with `TypeError`.
- Response headers travel as an ordered **list** of pairs (not a map), preserving duplicates such as `Set-Cookie`.
- Body carried as **base64** so `arrayBuffer()` and binary payloads are byte-exact, not UTF-8-lossy.

**Body encoding contract (2B, historical):**
- *Response* — Rust always returns `body_base64`. Guest `arrayBuffer()` = base64→bytes; `text()` = UTF-8-decode(bytes); `json()` = `JSON.parse(text())`.
- *Request* — guest `string` body → sent as UTF-8 text; `URLSearchParams`/`ArrayBuffer`/TypedArray → base64. QuickJS lacks `TextEncoder`/`TextDecoder`/`atob`/`btoa`, so `fetch-guest.ts` ships compact pure-JS UTF-8 and base64 codecs (~40 lines).

> The base64 wire encoding above described 2B. The 2026-07-19 binary-bridge refactor (see [`../decisions/2026-07-19-binary-envelope-not-channel.md`](../decisions/2026-07-19-binary-envelope-not-channel.md)) replaced it with the length-prefixed binary envelope for both buffered `net_fetch` and 2C's streaming commands — no base64, no JSON number arrays. The UTF-8 codecs remain (QuickJS still lacks `TextEncoder`/`TextDecoder`); the base64 codec is gone from the wire path.

**Explicit non-compliance points from 2B — all resolved by 2C (see `docs/architecture/security.md` § "Network access" for the delivered behavior):**
- ~~No `response.body` / `request.body` `ReadableStream` (fully buffered).~~ **Resolved:** `response.body` is a real, backpressured, pull-driven `ReadableStream` (`net_fetch_open`/`net_fetch_read`/`net_fetch_abort`, `src/agent/js-engine/guest/streams.ts`). Request bodies remain fully materialized to bytes guest-side (streamed *upload* stays out of scope, see § 10).
- ~~No `AbortSignal` cancellation of the in-flight network leg.~~ **Resolved:** guest `AbortController`/`AbortSignal` (`src/agent/js-engine/guest/abort.ts`) abort the pending `net_fetch_read`/close the stream via `net_fetch_abort`; a pre-aborted signal rejects `fetch()` immediately. `AbortSignal.timeout()` is intentionally NOT implemented — the guest sandbox has no timers.
- ~~No `Blob`/`FormData` bodies.~~ **Resolved:** guest `Blob`/`File`/`FormData` (`guest/blob.ts`, `guest/formdata.ts`); multipart serialization happens guest-side to bytes before the host ever sees them; `response.formData()` parses both multipart and urlencoded bodies.
- ~~`redirect`/`mode`/`credentials` init fields accepted but only partly honored.~~ **Resolved for `redirect`:** `follow` (with 301/302/303 POST→GET rewriting + body drop + cross-origin `Authorization`/`Cookie` stripping), `manual` (opaque-redirect response), and `error` are all fully implemented in the shared `fetch_with_approval` helper (§ 7). **`mode`/`credentials` remain documented no-ops** — not a gap, a deliberate decision: `reqwest` has no browser origin/CORS model or cookie jar, so there is nothing for these fields to gate on a native transport (see `docs/architecture/security.md`).
- `NET_FETCH_BODY_CAP_BYTES` (10 MB) response cap — **relocated, not removed.** Streaming `net_fetch_open`/`read` have no Rust-side total-size cap (only the bounded read-ahead buffer); the 10 MB ceiling now lives guest-side as `BODY_BUFFER_CAP_BYTES` on the buffered accessors (`.text()/.json()/.arrayBuffer()/.blob()`), which **reject** past it rather than truncate. Buffered `net_fetch` (still used by `web_fetch`) keeps its original Rust-side cap-and-truncate behavior unchanged.

## 7. Redirects (security-relevant)

`reqwest`'s automatic redirect following is **disabled** (`redirect::Policy::none()`). `net_fetch` follows redirects itself, and **re-runs `ApprovalStore.check` for each new origin** before following. Because grants persist for the session, `withApproval`'s replay transparently handles multi-origin chains: attempt 1 gets origin A approved and follows to B; B's `check` throws `NeedsApproval`; the dialog approves B; the replay walks A→B instantly and continues. A redirect chain that introduces more *new* origins than the `withApproval` retry budget (3) is a documented 2B limitation, fully addressed in 2C's redirect-mode handling. Max hop count is capped (20, matching the fetch spec's redirect limit) → `TypeError` on exceed.

## 8. Why no library (recorded so this isn't re-litigated)

No fetch polyfill/ponyfill fits a bare QuickJS guest with a custom transport:
- **whatwg-fetch** defines the classes but hardwires `XMLHttpRequest` and couples its body model to `Blob`/`FileReader`/`FormData` — none of which QuickJS provides. Adapting it ≈ writing our own, with worse auditability.
- **fetch-ponyfill / cross-fetch / isomorphic-fetch** wrap whatwg-fetch (browser/XHR) or node-fetch (Node `http`); the only pluggable seam is an XHR constructor.
- **node-fetch / undici / @web-std/fetch / @whatwg-node/fetch** depend on Node `Buffer`/`stream`/`http` or web `ReadableStream`.
- Implementing `XMLHttpRequest` under whatwg-fetch is *more* effort than hand-writing fetch (XHR's `readyState`/event state machine is larger than a buffered `Response`; still needs `Blob`+`FileReader` for correct binary; loses header fidelity through `getAllResponseHeaders()`'s string round-trip; and cannot deliver 2C streaming, so it would be discarded).

**Reuse that does pay off:** validate the hand-written classes against a vendored subset of the **Web Platform Tests** (`fetch/api/headers`, `request`, `response`) in vitest — the same suite browsers certify against. It grounds "spec-compliant" in something real and extends into 2C.

## 9. Testing (3-layer policy; Android mandatory)

| Layer | Coverage |
|---|---|
| **Rust unit** | Origin serialization (default-port omission, non-default port kept); `check` → `NeedsApproval` → grant → pass; non-http(s) scheme rejected; body cap + `truncated`; per-origin redirect re-check; hop-limit → error. |
| **vitest (Node)** | `Headers`/`Request`/`Response` semantics via the real `QuickJsEngine` against a mock host; `net-host-api` `withApproval` retry + init→payload mapping; `js-engine` `fetch` dispatch; codecs; tool-def description. |
| **WPT harness** | Vendored `fetch/api/{headers,request,response}` subset (network-independent files) run against the guest classes. |
| **Playwright E2E** | Guest `fetch` triggers the approval sheet; deny → `TypeError`; grant → `Response` with correct `status`/`headers`/`body`; second same-origin request does **not** re-prompt. |
| **Android emulator** | `tests/android/javascript-fetch.spec.ts` — real `reqwest` IPC + JSPI + MessagePort. **Required** per AGENTS.md (touches `src/agent/**`, `src-tauri/src/**`); the exact "green in vitest, red on Android" class of bug the policy targets. |

Layer 4 (journey) is **not** required: the grant is process-lifetime Rust state, not cross-tab UI state, and no setting in one tab changes another tab's behavior in 2B.

## 10. Out of scope for 2B (→ 2C)

Streaming request/response bodies via a chunked host-call channel (reworking the sync deferred-promise bridge into an event-streamed one); `AbortSignal` propagation to the network leg; `Blob`/`FormData` bodies; full `redirect`/`mode`/`credentials` mode semantics; a `settings.json` static allowlist (decision 4, deferrable independently).

**Status (2026-07-20): all of the above except the static allowlist are delivered.** 2C shipped response-body streaming (as a *pull*-based primitive over the existing binary envelope, not a chunked `Channel` — see [`../decisions/2026-07-20-js-fetch-pull-streaming.md`](../decisions/2026-07-20-js-fetch-pull-streaming.md) for why), `AbortSignal` network cancellation, `Blob`/`FormData` bodies, and full `redirect` mode handling (`mode`/`credentials` are handled as documented no-ops, not full semantics — see § 6). The plan for this work is [`../plans/2026-07-15-javascript-fetch-phase-2c-streaming.md`](../plans/2026-07-15-javascript-fetch-phase-2c-streaming.md).

**Still out of scope, deliberately deferred beyond 2C:**
- **`settings.json` static allowlist** (decision 4) — an independent enhancement (`ApprovalStore.auto_grant` per listed origin), not a compliance item.
- **Streamed request-body *upload*** (`duplex: "half"`) — request bodies are materialized to bytes guest-side before `net_fetch_open`. Matches the permanent WPT trim for duplex upload; revisit only if a real use case appears.
- **`llm_request` → pull consolidation** — `llm_request` keeps its own `Channel<LlmStreamEvent>` design (latency-critical SSE over the one Channel-capable hop); a future HTTP-layer refactor could re-express it on the streaming primitive proven here, but that was not done in 2C.
