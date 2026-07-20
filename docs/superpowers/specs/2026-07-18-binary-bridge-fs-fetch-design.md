# Binary Bridge: end-to-end binary content for `fs` and `fetch` (no base64)

**Date:** 2026-07-18
**Status:** Approved design; implementation deferred until after the `javascript-fetch-phase-2b` branch merges.
**Supersedes:** the base64 body transport in [`2026-07-15-javascript-fetch-network-permissions-design.md`](2026-07-15-javascript-fetch-network-permissions-design.md) § 6 (the guest keeps `arrayBuffer()`/byte semantics; only the *transport* changes).
**Related:** [`2026-07-14-javascript-tool-design.md`](2026-07-14-javascript-tool-design.md) (the `javascript` tool), [`../../architecture/security.md`](../../architecture/security.md).

---

## 1. Motivation

The `javascript` tool replaces PiDroid's **`bash`** tool, not pi-coding-agent's text-oriented `read`/`write` tools. `bash` gave the agent full binary file access (read an image, unzip an archive, hash a blob). The current `javascript` fs surface cannot:

- `fs.readFile` calls `fs_read_file`, which does `String::from_utf8(bytes)` (`fs_bridge.rs:118-120`) — a non-UTF-8 file **errors** (fails loudly, at least, rather than corrupting).
- `fs.writeFile` takes `content: String` and writes `content.as_bytes()` (`fs_bridge.rs:129-139`) — a JS string can't represent arbitrary bytes (e.g. a lone `0xFF`), so binary output is impossible.

So relative to `bash`, this is a **capability regression**, not a nicety gap.

Phase 2B's `fetch` carries response bodies as **base64 inside a JSON string** (`net_fetch` returns `body_base64`). That was a deliberate 2B scoping choice — ride the existing string bridge rather than rework it — but it means every fetch body is base64-encoded in Rust, JSON-stringified, JSON-parsed in the guest, then hand-decoded by guest JS. For a 10 MB body that's a ~13 MB string round-tripped twice.

**Decision:** rather than extend the base64-over-string approach to fs (digging the hole deeper), upgrade the host-call bridge to carry **binary content natively, end to end**, and convert **both** `fs` and `fetch` to use it. No base64 on the transport path.

## 2. The bridge, hop by hop — binary capability today

The guest→Rust path has five hops. Most are already binary-capable; one is a real blocker.

| # | Hop | Mechanism today | Binary-capable? | Change needed |
|---|-----|-----------------|-----------------|---------------|
| 1 | Guest (QuickJS) ↔ engine worker | `__pidroid_host_call(method, argsJson) → Promise<string>`; `ctx.getString`/`ctx.newString(JSON…)` (`quickjs-engine.ts:398-403`) | **Yes, unused.** `ctx.newArrayBuffer`/`ctx.getArrayBuffer` exist in quickjs-emscripten. | Redesign the host-call contract to carry typed values (JSON + ArrayBuffer), not one JSON string. |
| 2 | engine worker ↔ agent worker | `js_host_call.args: unknown[]` / `js_host_result.value?: unknown` over `MessagePort` (`types.ts:171-181`) | **Yes, already.** Structured clone carries `Uint8Array`/`ArrayBuffer` (and can *transfer* for zero-copy). | Stop JSON-stringifying in the relay; pass typed values through. |
| 3 | agent worker → **Android** `worker-tauri-proxy` | `serializeArgs` does `JSON.parse(JSON.stringify(args))` to rewrite Channel markers (`worker-tauri-proxy.ts:135-140`) | **NO — the real blocker.** A JSON round-trip turns a `Uint8Array` into `{"0":…}` and an `ArrayBuffer` into `{}`. | Replace the JSON round-trip with a binary-safe deep-copy that rewrites Channel markers without destroying typed arrays; optionally transfer. Mirror on the host's `rewriteChannelMarkers` (`worker-tauri-host.ts:81-104`). |
| 4 | main thread → Tauri `invoke` | `@tauri-apps/api` v2 | **Yes.** `InvokeArgs = … \| ArrayBuffer \| Uint8Array` (raw request body in); a command returning `tauri::ipc::Response` yields an `ArrayBuffer` (raw response out). The response `value` is already returned to the worker via structured-clone `postMessage` (`worker-tauri-host.ts:137-142`). | Use raw request/response (or a `Channel`) instead of JSON strings. |
| 5 | Tauri IPC ↔ Rust | `fs_read_file`→`String`, `net_fetch`→`body_base64` | **Machinery exists.** `fs_copy_in` already base64-decodes to `Vec<u8>` and writes (`fs_bridge.rs:254-272`); `llm_request` already streams raw `Vec<u8>` chunks over a `Channel` (`llm_request.rs`). | New/updated commands return `Vec<u8>` (via `ipc::Response` or `Channel`) and accept raw bodies; drop base64. |

**Bottom line on "is there a limitation?":** No fundamental one. QuickJS, MessagePort, and Tauri v2 are all binary-capable. The single PiDroid-specific blocker is hop 3 (the Android worker-proxy's JSON round-trip on invoke args), and it's a contained fix. Everything else is contract cleanup.

## 3. Guest API (what the agent sees)

The guest `fs` is redesigned to mirror Node's **`fs/promises`** (async — every call crosses the async host bridge, so there are no sync `*Sync` variants and no callback form). **No backwards-compat with the current text-only API is kept.** Mirroring Node is low-effort here *and net-simplifying*, because the encoding option folds the text/binary split into one method instead of two:

- `fs.readFile(path, options?)` — `options` is an encoding string or `{ encoding }`. **No encoding → `Uint8Array`**; **`"utf8"`/`"utf-8"` → `string`** (decoded guest-side). This one method is the whole text-vs-binary story — no separate `readBytes`.
- `fs.writeFile(path, data, options?)` — `data` is `string | Uint8Array | ArrayBuffer`. A string is UTF-8-encoded guest-side; bytes are written as-is. No separate `writeBytes`.
- `fs.readdir(path, options?)` — `string[]`, or Dirent-like `{ name, isDirectory(), isFile() }` with `{ withFileTypes: true }`. (Renamed from `readDir` to match Node.)
- `fs.stat(path)` — a `Stats`-like object with `isDirectory()`, `isFile()`, and `size`.
- `fs.mkdir(path, options?)` — honors `{ recursive: true }`.
- `fs.exists(path) → boolean` — pragmatic convenience kept (Node proper uses `access()`/`existsSync`; `exists` is what tool authors reach for and is unambiguous in an async API).
- `fs.glob(pattern, cwd?) → string[]` — unchanged; aligns with Node 22's `fs.glob`.

`fetch` is unchanged at the surface (`Response.arrayBuffer()/.text()/.json()`); only the transport under it changes — the body arrives as real bytes, so `arrayBuffer()` returns them directly and `text()` = `utf8Decode(bytes)`. Request bodies cross as bytes, not base64.

**Deliberate, low-cost deviations from Node:** binary reads yield `Uint8Array`, not `Buffer` (QuickJS has no `Buffer`); async-only (`fs/promises` shape); text decode/encode is guest-side (§ 4.4 picks the invalid-UTF-8 policy).

## 4. Transport design

### 4.1 Host-call contract (hops 1–2)
Replace the "one JSON string in, one JSON string out" contract with a typed envelope. The guest-visible host call carries a small **metadata JSON** plus zero or more **binary payloads**:

- Guest→host: `__pidroid_host_call(method, metaJson, ...buffers)` where `buffers` are QuickJS `ArrayBuffer` handles read host-side via `ctx.getArrayBuffer`.
- Host→guest: resolve the deferred promise to a QuickJS **object** `{ meta, body? }` where `meta` is the parsed JSON result and `body` (optional) is a `ctx.newArrayBuffer(bytes)`. Existing JSON-only methods (`stat`, `exists`, `readdir`, …) simply return `{ meta }` with no `body` — backward-compatible shape.

Over hop 2, `js_host_call.args` / `js_host_result.value` already accept `unknown`; pass `{ meta, buffers }` structures with real `Uint8Array`s (consider `transfer` for the large fetch/file buffers). Remove the `JSON.stringify`/`JSON.parse` currently in the relay glue for these methods.

### 4.2 Android worker-proxy (hop 3) — the load-bearing fix
`serializeArgs` (`worker-tauri-proxy.ts`) and `rewriteChannelMarkers` (`worker-tauri-host.ts`) must rewrite `__CHANNEL__:<id>` string markers **without** a JSON round-trip. Replace with a structured walk that: recurses plain objects/arrays, rewrites marker strings, and returns `ArrayBuffer`/typed-array/`Blob` values **by reference** (unchanged). Collect transferable buffers and pass them in `postMessage`'s transfer list for zero-copy. This hop is Android-only and must be verified on a device (see § 6).

### 4.3 Tauri boundary (hops 4–5)
- **Bytes out, no metadata (`fs_read_bytes`):** command returns `tauri::ipc::Response::new(bytes)`; JS `invoke` resolves to an `ArrayBuffer`.
- **Bytes out, with metadata (`fetch`):** mirror `llm_request` — a `Channel` emitting a `Headers { status, headers }` event then one or more `Body`/`Chunk { data: Vec<u8> }` events. This carries status/headers as JSON and the body as raw bytes in one call, **and doubles as the Phase 2C streaming foundation** (see § 7). A non-streaming first cut can emit a single `Chunk` with the whole buffered body.
- **Bytes in (`fs_write_bytes`, fetch request body):** pass the payload as a raw `invoke(cmd, uint8array)` body and carry small metadata (path, method, headers) via `tauri::ipc::Request` headers (Rust reads `request.body()` + `request.headers()`). *Open item:* confirm the ergonomics of combining a raw body with named metadata in one invoke; the fallback is a tiny JSON arg for metadata plus a `Channel`/second raw arg for bytes. Validate early — this is the least-exercised Tauri path here.

### 4.4 Rust (hop 5) — bytes only, no text layer
The Rust fs surface is **byte-only**; *all* text encoding/decoding happens guest-side. There is no reason to have both text and binary commands on the Rust side — a byte store plus guest-side UTF-8 is strictly simpler and removes the current `String::from_utf8` read (which errors on binary) and the `content: String` write:
- `fs_read_bytes(path) → Vec<u8>` (via `ipc::Response`) — **replaces** `fs_read_file`.
- `fs_write_bytes(path, <raw body>)` — **replaces** `fs_write_file`.
- `fs_stat` extended to `{ is_dir, size }`; `fs_mkdir` honors `recursive`; `fs_readdir`/`fs_exists` unchanged (JSON, no body).
- Sandbox path validation and approval gating unchanged (enforcement stays in Rust).

The guest does the text layer: `readFile(path, "utf8")` = `utf8Decode(fs_read_bytes(...))`; `writeFile(path, str)` = `fs_write_bytes(utf8Encode(str))`.

**Invalid-UTF-8 policy (pick deliberately):** Node's `readFile(…, "utf8")` is *lossy* (U+FFFD replacement) on invalid UTF-8; the current code *errors*. Recommend matching the just-shipped `web_fetch` body decode: **reject** non-UTF-8 for the string form and point the user at the `Uint8Array` form for binary — consistent with "never hand the agent mojibake." Whichever is chosen, it's a guest-side decision now (Rust just moves bytes).

`net_fetch`: return the body as raw bytes (Channel/`ipc::Response`) instead of `body_base64: String`; accept a raw request body. Drop base64 encode/decode. `NetFetchResponse`'s `body_base64` becomes a bytes payload; status/headers/`truncated` become a metadata event.

## 5. What gets deleted
- Rust: base64 encode of fetch bodies (`net_fetch.rs:145`) and the `body_base64` fields; base64 decode of request bodies. The **text fs commands** entirely — `fs_read_file`'s `String::from_utf8` and `fs_write_file`'s `content: String` — replaced by the byte pair. Rust no longer knows about text encodings.
- Guest: `bytesToBase64`/`base64ToBytes` leave the transport path (keep only if a guest-facing `btoa`/`atob` need remains). `utf8Encode`/`utf8Decode` stay — they now do *all* the text work, for both `fetch` `text()` and `fs.readFile/writeFile`'s encoding option.
- The current text-only `fs` API, and the "13 MB string round-tripped twice" per large fetch body.

## 6. Testing (Android is mandatory)

| Layer | Coverage |
|---|---|
| Rust unit | `fs_read_bytes`/`fs_write_bytes` round-trip arbitrary bytes (incl. non-UTF-8, empty, large); `net_fetch` returns byte body + metadata; path validation + approval unchanged. |
| vitest (Node) | Guest `fs.readFile`/`writeFile` (binary and `utf8`) round-trip via a mock host; `fetch` `arrayBuffer()` byte-exact with no base64; the binary-safe `serializeArgs`/`rewriteChannelMarkers` walk preserves `Uint8Array`/`ArrayBuffer` and still rewrites Channel markers (this is the regression guard for hop 3). |
| WPT | Existing fetch conformance stays green (body semantics unchanged at the surface). |
| Playwright E2E | Guest reads a seeded binary file byte-exact; fetch of a binary asset returns exact bytes; approval flow unchanged. |
| **Android emulator** | **Required and load-bearing** — hop 3 (the worker-proxy binary marshaling) and the real Tauri raw-IPC path only exist on device. This is precisely the "green in vitest, red on Android" class the policy targets. |

## 7. Relationship to Phase 2C (streaming)

2C reworks the sync deferred-promise bridge into an event-streamed channel for streaming request/response bodies. The bytes-out design here (§ 4.3, a `Channel` emitting a headers event then body chunks) **is** that channel's non-streaming first step. Recommendation: co-design the fetch bytes-out path with 2C so the `Channel` shape is chosen once — a single buffered `Chunk` now, multiple chunks (true streaming) in 2C — rather than building a base64-free-but-still-buffered transport that 2C then reworks again. `fs` binary can land independently and sooner (it needs no streaming).

### 7.1 Removing the artificial size cap (2C, via chunking)
Today `net_fetch` caps the buffered body at `NET_FETCH_BODY_CAP_BYTES` (10 MB) and truncates beyond, and an fs read materializes the whole file in one `Vec<u8>`. Those caps exist because a *fully-buffered* transport must bound memory. Once 2C adds **chunked/streaming** read/write — Rust reads/streams in chunks over the Channel; the guest consumes incrementally via a `ReadableStream`/async-iterator with backpressure — memory is bounded by the chunk size, not the file size. So **the fixed byte cap can be removed for the streamed path**: a guest using streaming read/write can process a multi-GB file or response without the whole thing ever being resident.

Caveat — buffered APIs stay memory-bounded, and that's a hard limit, not a policy one: `readFile(path)` (into one `Uint8Array`), `Response.arrayBuffer()`, and any whole-body read still materialize everything in the **QuickJS heap, which has a 64 MB per-context limit** (`ENGINE_MEMORY_LIMIT_BYTES` in `types.ts`). So removing the Rust cap doesn't make buffered reads unbounded — attempting to buffer a >64 MB file simply fails on the VM memory limit regardless. Net design: **drop the fixed 10 MB Rust cap** so streaming isn't artificially limited; **large files/bodies must use the streaming API** (buffering them can't fit the 64 MB VM anyway); and buffered convenience reads stay honest about that ceiling (a clear "too large — use streaming" error beats an opaque OOM). The cap thus becomes a property of *buffered vs streamed*, not a global constant.

## 8. Risks / open items
- **Hop 3 is the only novel risk** — get the binary-safe Channel-marker rewrite + transfer right, and test it on a device before anything else.
- **Raw-body + metadata in one Tauri invoke** (§ 4.3 bytes-in) is the least-proven ergonomic; prototype it first.
- **Transfer vs copy:** transferring `ArrayBuffer`s detaches them in the sender — safe for our one-shot host calls, but confirm no code re-reads a buffer after handing it to a host call.
- **Shared `fs` path:** the host-call contract change touches the path `fs.*` rides on; the existing fs/js-engine tests are the guard — they must stay green throughout.
- **One copy at the VM boundary is unavoidable** (`newArrayBuffer` copies into the QuickJS heap) — that's fine; it replaces base64 encode + JSON stringify + JSON parse + hand-decode with a single memcpy.

## 9. Rollout
Sequence once the 2B branch is merged:
1. Hop-3 binary-safe marshaling + its Node regression test (unblocks everything; Android-verify).
2. Host-call typed envelope (hops 1–2) with the fs/js-engine suite as guard.
3. Byte-only Rust fs commands (`fs_read_bytes`/`fs_write_bytes`, `fs_stat.size`, `mkdir recursive`) + the Node-`fs/promises` guest surface (`readFile`/`writeFile` with encoding option, `readdir`, `stat`, …). Independent of 2C.
4. Convert `net_fetch` off base64 (co-designed with 2C's Channel).
5. **2C:** chunked/streaming read/write; **drop the fixed `NET_FETCH_BODY_CAP_BYTES` cap** (§ 7.1), gating large files/bodies behind the streaming API with a clear over-64 MB error on the buffered path.
6. Delete the base64 transport path and the old text-only `fs` API; update `security.md` and the 2B/2C specs.

## Implementation notes (2026-07-20)

**Delivered:** rollout steps 1–4 + 6 above — hop-3 binary-safe marshaling (`src/lib/binary-marshal.ts`, shared by `worker-tauri-proxy.ts`/`worker-tauri-host.ts`), the typed host-call envelope (`__pidroid_host_call(method, argsJson, ...ArrayBuffers) → {metaJson, body?}`), byte-only Rust fs commands (`fs_read_bytes`/`fs_write_bytes`, replacing `fs_read_file`/`fs_write_file` outright — deleted, not deprecated) with the Node-`fs/promises`-shaped guest surface (`src/agent/js-engine/guest/`), and binary `net_fetch` (request/response bodies as real bytes, guest base64 codecs deleted, `web_fetch` extension migrated). Step 5 — 2C's chunked/streaming read/write and the `NET_FETCH_BODY_CAP_BYTES` removal (§ 7.1) — remains deferred to 2C.

**Deviations from § 4.3 ("Tauri boundary"):**
- **(a) No `Channel` for fetch bytes-out.** § 4.3 proposed mirroring `llm_request`'s `Channel`-based headers-then-chunks pattern. Implemented instead: a single length-prefixed envelope (`src/lib/binary-envelope.ts` ↔ `src-tauri/src/binary_envelope.rs`, layout `[u32 LE metaLen][meta JSON][payload]`) returned via `tauri::ipc::Response`, buffered in one shot. Reason: `Channel` events are delivered by `webview.eval` into the **main** webview, and service-hosted invokes (foreground service) dispatch through the main webview's `on_message` — there is no route from a `Channel` emit to the service WebView's own callback registry. A `Channel`-based fetch would work on desktop and break under service hosting. The buffered envelope also matches the pattern Tauri's own `fs` plugin uses for raw bodies (proven on Android), and the buffered-first-cut was never going to need true streaming before 2C anyway.
- **(b) Metadata rides inside the envelope, not `Request` headers.** § 4.3's bytes-in sketch considered `tauri::ipc::Request` headers for small metadata (path, method, headers) alongside a raw body. Implemented instead: metadata is always the JSON half of the same length-prefixed envelope used for bytes-out, on both `fs_write_bytes` (meta `{path}`) and `net_fetch` request bodies (meta `{url, method, headers, hasBody}`). This avoids header size/encoding limits and — same reason as (a) — works uniformly over the service bridge, which has no header support at all.
- **(c) The foreground-service JNI/`evaluateJavascript` hop keeps a base64 shim, deliberately.** That hop is JS-string-only (JNI `JavascriptInterface` args and `evaluateJavascript` are both strings); it is the one place in the whole bridge where base64 legitimately survives. `wrapServiceInvokeArgs` (TS) wraps binary invoke args as `{"__pidroidRawBase64": ...}` — the same marker `wrapBinaryInvokeBody` uses on the Android main-webview path — and `invoke_body_bytes` (`binary_envelope.rs`) unwraps it at the command on the way in; the existing `InvokeResponseBody::Raw` arm in `service_ipc.rs` base64-shims raw responses on the way out; callers normalize either direction through `invokeResultToBytes`. Everywhere else on the bridge, base64 is gone.
- **(d) Invalid-UTF-8 policy: reject**, as § 4.4 recommended. `fs.readFile(path, "utf8")` throws a `TypeError` on non-UTF-8 bytes via `utf8DecodeStrict` rather than lossily substituting U+FFFD; `Response.text()` keeps its existing lossy WHATWG-style decode (no change to the WPT-covered surface).
- **Hand-rolled envelope, not CBOR/Protobuf.** See the decision doc for the full rationale: [`../decisions/2026-07-19-binary-envelope-not-channel.md`](../decisions/2026-07-19-binary-envelope-not-channel.md).

**Known issue, pre-existing, not caused by this work:** a ~1/1000 guest-fetch approval-surfacing race — the per-origin approval sheet can occasionally fail to surface, wedging the tool call "pending" — was characterized during this branch's Android verification. It predates the binary-transport change — full characterization, ruled-out causes, and the recommended next diagnostic step are in [`../explorations/2026-07-20-fetch-approval-surfacing-race.md`](../explorations/2026-07-20-fetch-approval-surfacing-race.md); nothing in the binary bridge introduces or worsens it.

**Android device findings (2026-07-20, on-emulator verification):**
- **(e) Android request bodies cannot be `Raw` — they ride the base64 marker.** Tauri's IPC cannot POST a raw body on Android (`shouldInterceptRequest` exposes no request body); its `postMessage` fallback would stringify a bare `Uint8Array` into a ~4×-size JSON number array. So `wrapBinaryInvokeBody` (`src/lib/binary-envelope.ts`) wraps binary invoke bodies as `{"__pidroidRawBase64": "<b64>"}` (~1.33×) on Android and passes genuine raw bytes on desktop; the foreground-service path produces the same marker via `wrapServiceInvokeArgs`. `invoke_body_bytes` (`binary_envelope.rs`) is the single Rust-side unwrap for both forms and **rejects** bare number arrays (a rejected array means a call site bypassed the wrapper). Responses are unaffected: raw bytes come back as real `ArrayBuffer`s on every platform.
- **(f) The CSP must allow Tauri's internal IPC origin.** Large (≥1KB) raw responses are delivered by an internal `plugin:__TAURI_CHANNEL__|fetch` request over the `ipc://` custom protocol; `connect-src 'self'` blocks it, which silently nulls every large binary response on device. `tauri.conf.json`'s CSP now carries `connect-src 'self' ipc: http://ipc.localhost` — do not "clean up" that entry.
