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

**`fs` — add binary, keep text as convenience:**
- `fs.readBytes(path): Promise<Uint8Array>` — raw bytes, no UTF-8 requirement.
- `fs.writeBytes(path, bytes: Uint8Array | ArrayBuffer): Promise<void>`.
- `fs.readFile`/`fs.writeFile` stay (text ergonomics) but are re-expressed on the byte path: `readFile = utf8Decode(readBytes)` (preserving today's "valid UTF-8 or error" contract), `writeFile = writeBytes(utf8Encode(str))`. One code path, two surfaces — mirrors Node's `readFile(path)` vs `readFile(path, "utf8")`.

**`fetch` — unchanged surface, real bytes underneath:**
- `Response.arrayBuffer()` / `.text()` / `.json()` keep their signatures. The body arrives as actual bytes over the bridge; `arrayBuffer()` returns them directly (no base64 decode), `text()` = `utf8Decode(bytes)`.
- Request bodies (`Uint8Array`/`ArrayBuffer`/string) cross as bytes, not base64.

## 4. Transport design

### 4.1 Host-call contract (hops 1–2)
Replace the "one JSON string in, one JSON string out" contract with a typed envelope. The guest-visible host call carries a small **metadata JSON** plus zero or more **binary payloads**:

- Guest→host: `__pidroid_host_call(method, metaJson, ...buffers)` where `buffers` are QuickJS `ArrayBuffer` handles read host-side via `ctx.getArrayBuffer`.
- Host→guest: resolve the deferred promise to a QuickJS **object** `{ meta, body? }` where `meta` is the parsed JSON result and `body` (optional) is a `ctx.newArrayBuffer(bytes)`. Existing JSON-only methods (`stat`, `exists`, `readDir`, …) simply return `{ meta }` with no `body` — backward-compatible shape.

Over hop 2, `js_host_call.args` / `js_host_result.value` already accept `unknown`; pass `{ meta, buffers }` structures with real `Uint8Array`s (consider `transfer` for the large fetch/file buffers). Remove the `JSON.stringify`/`JSON.parse` currently in the relay glue for these methods.

### 4.2 Android worker-proxy (hop 3) — the load-bearing fix
`serializeArgs` (`worker-tauri-proxy.ts`) and `rewriteChannelMarkers` (`worker-tauri-host.ts`) must rewrite `__CHANNEL__:<id>` string markers **without** a JSON round-trip. Replace with a structured walk that: recurses plain objects/arrays, rewrites marker strings, and returns `ArrayBuffer`/typed-array/`Blob` values **by reference** (unchanged). Collect transferable buffers and pass them in `postMessage`'s transfer list for zero-copy. This hop is Android-only and must be verified on a device (see § 6).

### 4.3 Tauri boundary (hops 4–5)
- **Bytes out, no metadata (`fs.readBytes`):** command returns `tauri::ipc::Response::new(bytes)`; JS `invoke` resolves to an `ArrayBuffer`.
- **Bytes out, with metadata (`fetch`):** mirror `llm_request` — a `Channel` emitting a `Headers { status, headers }` event then one or more `Body`/`Chunk { data: Vec<u8> }` events. This carries status/headers as JSON and the body as raw bytes in one call, **and doubles as the Phase 2C streaming foundation** (see § 7). A non-streaming first cut can emit a single `Chunk` with the whole buffered body.
- **Bytes in (`fs.writeBytes`, fetch request body):** pass the payload as a raw `invoke(cmd, uint8array)` body and carry small metadata (path, method, headers) via `tauri::ipc::Request` headers (Rust reads `request.body()` + `request.headers()`). *Open item:* confirm the ergonomics of combining a raw body with named metadata in one invoke; the fallback is a tiny JSON arg for metadata plus a `Channel`/second raw arg for bytes. Validate early — this is the least-exercised Tauri path here.

### 4.4 Rust (hop 5)
- `fs_bridge`: add `fs_read_bytes` (returns `Vec<u8>` via `ipc::Response`) and `fs_write_bytes` (raw body in). Re-express `fs_read_file`/`fs_write_file` on top, or keep them and add the byte pair. Preserve all sandbox path validation and approval gating unchanged (enforcement stays in Rust).
- `net_fetch`: return the body as raw bytes (Channel/`ipc::Response`) instead of `body_base64: String`; accept a raw request body. Drop base64 encode/decode. `NetFetchResponse`'s `body_base64`/`truncated` become a bytes payload + a metadata event.

## 5. What gets deleted
- Rust: base64 encode of fetch bodies (`net_fetch.rs:145`) and the `body_base64` request/response fields; base64 decode of request bodies.
- Guest: `bytesToBase64`/`base64ToBytes` are no longer on the transport path (keep only if a guest-facing `btoa`/`atob`-like need remains; otherwise remove). `utf8Encode`/`utf8Decode` stay (needed for `text()` and the `readFile`/`writeFile` wrappers).
- The "13 MB string round-tripped twice" per large fetch body.

## 6. Testing (Android is mandatory)

| Layer | Coverage |
|---|---|
| Rust unit | `fs_read_bytes`/`fs_write_bytes` round-trip arbitrary bytes (incl. non-UTF-8, empty, large); `net_fetch` returns byte body + metadata; path validation + approval unchanged. |
| vitest (Node) | Guest `fs.readBytes`/`writeBytes` round-trip via a mock host; `fetch` `arrayBuffer()` byte-exact with no base64; the binary-safe `serializeArgs`/`rewriteChannelMarkers` walk preserves `Uint8Array`/`ArrayBuffer` and still rewrites Channel markers (this is the regression guard for hop 3). |
| WPT | Existing fetch conformance stays green (body semantics unchanged at the surface). |
| Playwright E2E | Guest reads a seeded binary file byte-exact; fetch of a binary asset returns exact bytes; approval flow unchanged. |
| **Android emulator** | **Required and load-bearing** — hop 3 (the worker-proxy binary marshaling) and the real Tauri raw-IPC path only exist on device. This is precisely the "green in vitest, red on Android" class the policy targets. |

## 7. Relationship to Phase 2C (streaming)

2C reworks the sync deferred-promise bridge into an event-streamed channel for streaming request/response bodies. The bytes-out design here (§ 4.3, a `Channel` emitting a headers event then body chunks) **is** that channel's non-streaming first step. Recommendation: co-design the fetch bytes-out path with 2C so the `Channel` shape is chosen once — a single buffered `Chunk` now, multiple chunks (true streaming) in 2C — rather than building a base64-free-but-still-buffered transport that 2C then reworks again. `fs` binary can land independently and sooner (it needs no streaming).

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
3. `fs.readBytes`/`writeBytes` + Rust byte commands (independent of 2C).
4. Convert `net_fetch` off base64 (co-designed with 2C's Channel).
5. Delete the base64 transport path; update `security.md` and the 2B/2C specs.
