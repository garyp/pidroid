# Decision: binary bytes-out transport is a length-prefixed envelope, not a `Channel`

**Status:** Accepted (2026-07-19)
**Builds on:** [`../specs/2026-07-18-binary-bridge-fs-fetch-design.md`](../specs/2026-07-18-binary-bridge-fs-fetch-design.md) § 4.3, § 4.4
**Related:** [`2026-05-20-foreground-service-ipc.md`](2026-05-20-foreground-service-ipc.md), [`2026-05-20-worker-test-seam-channel.md`](2026-05-20-worker-test-seam-channel.md)

## Context

The binary bridge design doc's § 4.3 ("Tauri boundary") proposed two shapes for the Rust↔JS hop:

- **Bytes out, with metadata** (`net_fetch`): mirror `llm_request.rs` — a Tauri `Channel` emitting a `Headers { status, headers }` event, then one or more `Body`/`Chunk { data: Vec<u8> }` events. A non-streaming first cut would emit a single `Chunk` with the whole buffered body. This was explicitly pitched as doubling as the Phase 2C streaming foundation (§ 7).
- **Bytes in, with metadata** (`fs_write_bytes`, fetch request body): a raw `invoke(cmd, uint8array)` body plus small metadata carried via `tauri::ipc::Request` headers, with a fallback of a JSON arg + a second raw arg noted as unproven ("validate early — this is the least-exercised Tauri path here").

Both were left as directionally-right sketches with open ergonomics questions, to be resolved during implementation.

## The finding that forced a different design

`Channel` events are delivered by Tauri calling `webview.eval(...)` against a **specific webview handle** captured when the `Channel` was constructed. On desktop that's the only webview, so it's a non-issue. On Android, PiDroid can host the agent worker inside a foreground-service WebView (see [`2026-05-20-foreground-service-ipc.md`](2026-05-20-foreground-service-ipc.md)) that is *not* the main app webview. Service-hosted invokes dispatch through the **main** webview's `on_message` — there is no code path from a `Channel::send` back into the service WebView's own callback registry. A `Channel`-based `net_fetch` would work correctly under normal (main-webview) hosting and silently misdeliver — or simply never resolve the guest's pending promise — under service hosting.

This is exactly the class of bug the "green in vitest, red on Android" policy in `AGENTS.md` exists to catch, except here it's narrower: it would have been green on desktop dev *and* on a bare Android emulator run without the foreground service exercised, and only broken once a session was actually backgrounded into the service WebView — the scenario the service exists for in the first place.

## Decision

Use a **single buffered, length-prefixed envelope** for both bytes-out and bytes-in, instead of a `Channel`:

- Wire layout: `[u32 LE metaLen][meta JSON][payload bytes]`, implemented once and shared: `src/lib/binary-envelope.ts` (TS encode/decode) and `src-tauri/src/binary_envelope.rs` (Rust encode/decode), pinned by byte-layout tests on both sides so the two implementations can't drift.
- **Bytes out** (`fs_read_bytes`, `net_fetch` response): the command returns the envelope as a `tauri::ipc::Response` body — no metadata in headers, no `Channel`. `net_fetch`'s meta is `{status, statusText, url, headers, truncated}`; `fs_read_bytes` has no metadata (raw bytes only, matching § 4.3's plain bytes-out case).
- **Bytes in** (`fs_write_bytes`, `net_fetch` request): the same envelope shape is the raw `invoke` body. `fs_write_bytes`'s meta is `{path}`; `net_fetch`'s request meta is `{url, method, headers, hasBody}` (camelCase to match the TS side). This resolves § 4.3's open ergonomics question directly — no `Request` headers involved, and no unproven raw-body-plus-headers combination to validate.

This also settles § 4.3's "bytes in" open item: rather than prototyping raw-body-plus-`Request`-headers (never proven, flagged as the least-exercised path), metadata always rides inside the same envelope used for bytes-out. One codec, one framing, both directions.

## Why a hand-rolled envelope and not CBOR / Protobuf

Raised during implementation: why invent a wire format instead of using an existing binary serialization?

- The "custom format" is only **4 bytes of framing** (a length prefix). All the structure that would actually benefit from a schema-evolution story — optional fields, renames, new fields — lives in the JSON meta half, and JSON already has that story: `#[serde(default)]` on the Rust side, optional TS properties on the other. CBOR/Protobuf would buy evolution semantics the JSON half already has for free.
- The payload half is **deliberately opaque bytes** — file contents, a fetch body. No serializer should touch it; a general-purpose binary format doesn't help here, it just adds a decode step.
- A CBOR (or Protobuf) decoder would need to exist **twice**: once in the worker bundle, and once inlined into the `addInitScript`-injected Playwright `tauri-mock.ts`, which cannot `import` anything (see [`2026-05-20-worker-test-seam-channel.md`](2026-05-20-worker-test-seam-channel.md) for the same import-boundary constraint on the test-seam channel). The hand-rolled envelope is ~15 inline lines to reimplement in that context; a usable CBOR subset is 60–80 lines of subtler code to get byte-exact in two places.
- There is no multi-field schema to protect — exactly two logical fields (`meta`, `payload`) cross the boundary. Schema-evolution machinery is solving a problem this interface doesn't have.
- 2C's streaming rework will revisit the framing anyway (see Consequences below), so investing in a general-purpose serializer now is front-loading complexity that may not survive the next redesign unchanged.

**Revisit trigger:** if the envelope ever needs to carry more than one payload, or needs framing versioning (not just JSON-field evolution), switch to CBOR rather than extending the hand-rolled framing further. A second payload or a version byte is the signal that the "it's just 4 bytes of framing" argument above no longer holds.

## Consequences

**Positive:**
- Works identically under main-webview and service-webview hosting — no `Channel`-routing hazard.
- One codec pair (`binary-envelope.ts` / `binary_envelope.rs`) is the single interchange point for every binary command (`fs_read_bytes`, `fs_write_bytes`, `net_fetch` both directions), rather than a different shape per command.
- Resolves both of § 4.3's open ergonomics questions (metadata-via-headers, raw-body-plus-headers) by not needing either.

**Negative / deferred:**
- **Fully buffered, not streamed.** The whole body is materialized before the envelope is built (sender) and before it's usable (receiver) — this is rollout step 5, still owned by Phase 2C. § 7.1's `NET_FETCH_BODY_CAP_BYTES` removal is gated on that streaming rework, not this decision.
- **2C must design its own streaming transport.** Whatever 2C uses for chunked read/write — a `Channel`, an async-iterator-over-invokes, or something else — must independently solve the same service-webview routing problem this decision found for `Channel`. It cannot simply extend the buffered envelope into a chunk stream on the current framing; two payloads or a chunk index would already cross this doc's revisit trigger.
- The envelope's `meta` JSON has no version field today (relying on serde defaults / optional TS props for evolution); if 2C's framing changes shape, that's the point to add one — see the CBOR revisit trigger above, which effectively subsumes it.
