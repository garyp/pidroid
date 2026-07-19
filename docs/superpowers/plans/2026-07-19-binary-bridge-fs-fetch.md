# Binary Bridge (fs + fetch) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Carry file and fetch bodies as real bytes end-to-end between the QuickJS guest and Rust — no base64, no JSON-mangled typed arrays — per the approved design [`../specs/2026-07-18-binary-bridge-fs-fetch-design.md`](../specs/2026-07-18-binary-bridge-fs-fetch-design.md), and replace the guest `fs` API with the Node-`fs/promises`-shaped surface from that design § 3.

**Architecture:** Five hops (QuickJS ↔ engine worker ↔ agent worker ↔ main thread ↔ Tauri ↔ Rust) become binary-capable. Hop 3 (the Android worker-proxy's JSON round-trip) gets a structured-clone-safe walk. The QuickJS host-call contract becomes `__pidroid_host_call(method, argsJson, ...ArrayBuffers) → Promise<{ metaJson, body? }>`. The Tauri boundary uses raw invoke bodies in (`tauri::ipc::Request`) and raw responses out (`tauri::ipc::Response`), with metadata carried in a **length-prefixed binary envelope** (`[u32 LE metaLen][meta JSON][payload]`) shared by TS and Rust. The Android foreground-service bridge (JNI strings / `evaluateJavascript` — physically incapable of binary) keeps a base64 shim at exactly that hop, in both directions.

**Tech Stack:** TypeScript (strict, verbatimModuleSyntax), quickjs-emscripten-core 0.32 (`newArrayBuffer`/`getArrayBuffer`), Tauri 2.11 (`ipc::Request`/`ipc::Response`/`InvokeBody::Raw`), Rust, vitest, Playwright, Android emulator suite.

## Global Constraints

- Design doc: `docs/superpowers/specs/2026-07-18-binary-bridge-fs-fetch-design.md`. Phase 2C streaming and the 10 MB cap removal (design § 7/7.1, rollout step 5) are **out of scope** — `NET_FETCH_BODY_CAP_BYTES` stays.
- **No backwards-compat with the old text-only guest `fs` API** (design § 3). The old Rust text commands `fs_read_file`/`fs_write_file` are **deleted** by the end (design § 5) and every consumer migrated.
- Guest surface: `fs.readFile(path, options?)` (no encoding → `Uint8Array`; `"utf8"`/`"utf-8"` → `string`, **rejecting** invalid UTF-8), `fs.writeFile(path, data)` (`string | Uint8Array | ArrayBuffer`), `fs.readdir` (Node name; `{ withFileTypes }`), `fs.stat` (`isDirectory()`, `isFile()`, `size`), `fs.mkdir` (recursive semantics — the sandbox driver is `create_dir_all`), `fs.exists`, `fs.glob`. `fetch` surface unchanged.
- **Deviation from design § 4.3 (approved rationale, record in Task 9):** no Tauri `Channel` for fetch bytes-out and no `Request`-header metadata. Both directions use the binary envelope over raw invoke bodies / `ipc::Response` instead. Reasons: (a) Channel messages are delivered by `webview.eval` into the **main** webview, which cannot reach the service WebView's callback registry (the service bridge dispatches through the main webview's `on_message`), so a Channel-based fetch would break under foreground-service hosting; (b) the raw-body + raw-response invoke pattern is exactly what Tauri's official fs plugin uses, so it is proven on Android; (c) the envelope avoids header size/encoding limits. 2C still owns true streaming and may introduce its channel then.
- `tests/**/*.test.ts` (`npm test`), `cargo test` (from `src-tauri/`), and `npm run build` (type-check) must be green at the end of **every** task.
- Buffers are **copied, not transferred** across `postMessage` (design § 8 transfer-detach risk; `withApproval` replays re-send the same request buffer). Zero-copy transfer is a later optimization.
- Android verification (Task 10) is **mandatory** before reporting done — this feature is the exact "green in vitest, red on Android" shape AGENTS.md warns about. Cycle budgets never mean skipping the Android run.
- Commit after every task on branch `claude/js-fetch-binary-transport-sf5hxh`.

## Wire formats (reference for all tasks)

**Binary envelope** (TS `src/lib/binary-envelope.ts` ↔ Rust `src-tauri/src/binary_envelope.rs`):

```
bytes 0..4    u32 little-endian = byte length of meta JSON
bytes 4..4+N  meta JSON, UTF-8
bytes 4+N..   payload bytes
```

**Command wire shapes:**

| Command | Args in | Result out |
|---|---|---|
| `fs_read_bytes` | JSON `{ path }` | raw bytes (`ipc::Response`) → JS `ArrayBuffer` |
| `fs_write_bytes` | raw envelope; meta = `{ "path": string }`, payload = content | JSON `null` |
| `net_fetch` | raw envelope; meta = `{ url, method?, headers: [k,v][], hasBody: bool }` (camelCase), payload = request body (empty when `hasBody` false) | raw envelope; meta = `{ status, statusText, url, headers: [k,v][], truncated }`, payload = response body |

**Service-bridge shim** (string-only JNI hop): JS wraps a binary args value as `{"__pidroidRawBase64": "<b64>"}`; Rust unwraps to `InvokeBody::Raw`. Raw *responses* already arrive as base64 JSON strings via `service_ipc.rs`'s existing `InvokeResponseBody::Raw` arm; callers normalize with `invokeResultToBytes` (handles `ArrayBuffer`, `Uint8Array`, base64 `string`).

**QuickJS host-call contract v2:**

```
guest → engine:  __pidroid_host_call(method: string, argsJson: string, ...buffers: ArrayBuffer[])
engine → guest:  Promise<{ metaJson: string, body?: ArrayBuffer }>
```

JSON-only methods return `{ metaJson }`; `readFile` returns `{ metaJson: "null", body }`; `fetch` returns both.

---

### Task 1: Binary-safe proxy marshaling (hop 3)

The Android worker-proxy currently destroys typed arrays with `JSON.parse(JSON.stringify(args))`; the main-thread host's marker rewrite rebuilds objects entry-by-entry (loses binary too). Replace both with one shared structured walk.

**Files:**
- Create: `src/lib/binary-marshal.ts`
- Modify: `src/agent/worker-tauri-proxy.ts:131-141` (`serializeArgs`)
- Modify: `src/lib/worker-tauri-host.ts:81-105` (`rewriteChannelMarkers`)
- Test: `tests/binary-marshal.test.ts`

**Interfaces:**
- Produces: `marshalInvokeArgs(value: unknown, rewriteString?: (s: string) => string): unknown` — deep-copies plain objects/arrays, invokes `toJSON()` where present (Tauri `Channel` → `__CHANNEL__:<id>` marker), applies `rewriteString` to every string, and returns `ArrayBuffer`/`ArrayBuffer` views (`Uint8Array` etc.) **by reference, untouched**.

- [ ] **Step 1: Write the failing test**

```ts
// tests/binary-marshal.test.ts
import { describe, expect, it } from "vitest";
import { marshalInvokeArgs } from "../src/lib/binary-marshal";

describe("marshalInvokeArgs", () => {
  it("returns typed arrays and ArrayBuffers by reference, at any depth", () => {
    const bytes = new Uint8Array([0, 255, 254, 1]);
    const buf = new ArrayBuffer(8);
    const input = { a: bytes, nested: { list: [buf, "x"] } };
    const out = marshalInvokeArgs(input) as typeof input;
    expect(out.a).toBe(bytes);
    expect(out.nested.list[0]).toBe(buf);
    expect(out).not.toBe(input); // plain objects are copied
  });

  it("passes a bare Uint8Array through unchanged (raw invoke body)", () => {
    const bytes = new Uint8Array([1, 2, 3]);
    expect(marshalInvokeArgs(bytes)).toBe(bytes);
  });

  it("rewrites marker strings when a rewriter is provided", () => {
    const out = marshalInvokeArgs(
      { onEvent: "__CHANNEL__:7", deep: ["__CHANNEL__:7"] },
      (s) => (s === "__CHANNEL__:7" ? "__CHANNEL__:99" : s),
    );
    expect(out).toEqual({ onEvent: "__CHANNEL__:99", deep: ["__CHANNEL__:99"] });
  });

  it("serializes objects with toJSON (Channel-like) before walking", () => {
    const channelLike = { id: 5, toJSON: () => "__CHANNEL__:5" };
    const out = marshalInvokeArgs({ onEvent: channelLike });
    expect(out).toEqual({ onEvent: "__CHANNEL__:5" });
  });

  it("preserves null/undefined/primitives and drops nothing", () => {
    const input = { n: null, u: undefined, b: true, x: 4, s: "s" };
    expect(marshalInvokeArgs(input)).toEqual(input);
    expect(marshalInvokeArgs(null)).toBeNull();
  });
});
```

- [ ] **Step 2: Run it — expect FAIL** (`npx vitest run tests/binary-marshal.test.ts`; module doesn't exist).

- [ ] **Step 3: Implement**

```ts
// src/lib/binary-marshal.ts
// Structured-clone-safe walk over Tauri invoke args. Replaces the old
// JSON.parse(JSON.stringify(args)) round-trip in worker-tauri-proxy (which
// turned a Uint8Array into {"0":…} and an ArrayBuffer into {}) and the
// entry-by-entry rebuild in worker-tauri-host. Binary values (ArrayBuffer and
// every ArrayBuffer view) are returned BY REFERENCE — postMessage's structured
// clone carries them intact. Objects exposing toJSON (Tauri Channel →
// "__CHANNEL__:<id>") are serialized via toJSON first, matching what
// JSON.stringify did. `rewriteString` (when given) is applied to every string,
// which is how the host side rewrites Channel markers from worker-local ids
// to main-thread callback ids.
export function marshalInvokeArgs(
  value: unknown,
  rewriteString?: (s: string) => string,
): unknown {
  if (typeof value === "string") return rewriteString ? rewriteString(value) : value;
  if (value === null || typeof value !== "object") return value;
  if (value instanceof ArrayBuffer || ArrayBuffer.isView(value)) return value;
  const withToJson = value as { toJSON?: unknown };
  if (typeof withToJson.toJSON === "function") {
    return marshalInvokeArgs((withToJson.toJSON as () => unknown)(), rewriteString);
  }
  if (Array.isArray(value)) return value.map((v) => marshalInvokeArgs(v, rewriteString));
  const out: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(value)) out[k] = marshalInvokeArgs(v, rewriteString);
  return out;
}
```

- [ ] **Step 4: Run the test — expect PASS.**

- [ ] **Step 5: Wire both sides.** In `src/agent/worker-tauri-proxy.ts` replace `serializeArgs`'s body (and its comment) with:

```ts
import { marshalInvokeArgs } from "../lib/binary-marshal";
// … (top of file, alongside the process-shim import)

// Walk args, serializing Channel objects via their toJSON (→ "__CHANNEL__:id"
// markers) while preserving ArrayBuffer/typed-array values by reference so a
// raw invoke body or a binary field survives postMessage's structured clone.
// The worker callback id is the same id the host recognises (registered via
// register_callback), so no marker rewriting is needed on this side.
function serializeArgs(args: unknown): unknown {
  if (args == null) return args;
  return marshalInvokeArgs(args);
}
```

In `src/lib/worker-tauri-host.ts` replace the whole `rewriteChannelMarkers` function with:

```ts
import { marshalInvokeArgs } from "./binary-marshal";
// … (top of file)

  function rewriteChannelMarkers(value: unknown): unknown {
    return marshalInvokeArgs(value, (s) => {
      const match = /^__CHANNEL__:(\d+)$/.exec(s);
      if (!match) return s;
      const workerId = Number(match[1]);
      const mainId = workerToMainCallbackId.get(workerId);
      if (mainId === undefined) {
        console.warn(
          "[worker-tauri-host] channel marker references unregistered workerCallbackId",
          workerId,
        );
        return s;
      }
      return `__CHANNEL__:${mainId}`;
    });
  }
```

- [ ] **Step 6: Full check.** `npm test` and `npm run build` — expect PASS (no behavior change for existing JSON-shaped args).

- [ ] **Step 7: Commit.** `git add -A && git commit -m "feat(bridge): binary-safe invoke-arg marshaling through the worker proxy (hop 3)"`

---

### Task 2: Binary envelope codec (TS + Rust)

**Files:**
- Create: `src/lib/binary-envelope.ts`
- Create: `src-tauri/src/binary_envelope.rs`
- Modify: `src-tauri/src/lib.rs` (add `mod binary_envelope;` next to the other module declarations)
- Test: `tests/binary-envelope.test.ts`; Rust `#[cfg(test)]` in `binary_envelope.rs`

**Interfaces:**
- Produces (TS): `encodeBinaryEnvelope(meta: unknown, payload: Uint8Array): Uint8Array`; `decodeBinaryEnvelope(bytes: Uint8Array): { meta: unknown; payload: Uint8Array }`; `invokeResultToBytes(value: unknown): Uint8Array`.
- Produces (Rust): `pub fn encode_envelope(meta_json: &str, payload: &[u8]) -> Vec<u8>`; `pub fn decode_envelope(bytes: &[u8]) -> Result<(String, &[u8]), String>`.

- [ ] **Step 1: Write the failing TS test**

```ts
// tests/binary-envelope.test.ts
import { describe, expect, it } from "vitest";
import {
  decodeBinaryEnvelope,
  encodeBinaryEnvelope,
  invokeResultToBytes,
} from "../src/lib/binary-envelope";

describe("binary envelope", () => {
  it("round-trips meta + payload", () => {
    const payload = new Uint8Array([0, 255, 128, 7]);
    const bytes = encodeBinaryEnvelope({ path: "/work/α.bin" }, payload);
    const { meta, payload: out } = decodeBinaryEnvelope(bytes);
    expect(meta).toEqual({ path: "/work/α.bin" });
    expect(Array.from(out)).toEqual([0, 255, 128, 7]);
  });

  it("has the documented byte layout (u32 LE meta length)", () => {
    const bytes = encodeBinaryEnvelope({}, new Uint8Array([9]));
    // meta JSON is "{}" (2 bytes)
    expect(Array.from(bytes.slice(0, 4))).toEqual([2, 0, 0, 0]);
    expect(bytes[4]).toBe("{".charCodeAt(0));
    expect(bytes[6]).toBe(9);
  });

  it("round-trips an empty payload", () => {
    const { meta, payload } = decodeBinaryEnvelope(encodeBinaryEnvelope({ a: 1 }, new Uint8Array(0)));
    expect(meta).toEqual({ a: 1 });
    expect(payload.length).toBe(0);
  });

  it("rejects truncated envelopes", () => {
    expect(() => decodeBinaryEnvelope(new Uint8Array([1, 0]))).toThrow(/envelope/i);
    // header says 100 bytes of meta but only 1 follows
    expect(() => decodeBinaryEnvelope(new Uint8Array([100, 0, 0, 0, 123]))).toThrow(/envelope/i);
  });
});

describe("invokeResultToBytes", () => {
  it("accepts ArrayBuffer and Uint8Array", () => {
    expect(Array.from(invokeResultToBytes(new Uint8Array([1, 2]).buffer))).toEqual([1, 2]);
    const u8 = new Uint8Array([3]);
    expect(invokeResultToBytes(u8)).toBe(u8);
  });

  it("decodes a base64 string (service-bridge shim)", () => {
    // btoa("\x00\xff\x01")
    expect(Array.from(invokeResultToBytes("AP8B"))).toEqual([0, 255, 1]);
  });

  it("rejects anything else with a clear error", () => {
    expect(() => invokeResultToBytes(42)).toThrow(/binary invoke result/);
    expect(() => invokeResultToBytes({ 0: 1 })).toThrow(/binary invoke result/);
  });
});
```

- [ ] **Step 2: Run — expect FAIL.** `npx vitest run tests/binary-envelope.test.ts`

- [ ] **Step 3: Implement TS**

```ts
// src/lib/binary-envelope.ts
// The length-prefixed binary envelope carrying "metadata JSON + payload bytes"
// through a single raw Tauri invoke body / ipc::Response. Layout (must match
// src-tauri/src/binary_envelope.rs exactly):
//   bytes 0..4    u32 little-endian = meta JSON byte length
//   bytes 4..4+N  meta JSON (UTF-8)
//   bytes 4+N..   payload
// See docs/superpowers/specs/2026-07-18-binary-bridge-fs-fetch-design.md § 4.3
// and the implementation-notes section for why this replaces Channel events.

export function encodeBinaryEnvelope(meta: unknown, payload: Uint8Array): Uint8Array {
  const metaBytes = new TextEncoder().encode(JSON.stringify(meta));
  const out = new Uint8Array(4 + metaBytes.length + payload.length);
  new DataView(out.buffer).setUint32(0, metaBytes.length, true);
  out.set(metaBytes, 4);
  out.set(payload, 4 + metaBytes.length);
  return out;
}

export function decodeBinaryEnvelope(bytes: Uint8Array): { meta: unknown; payload: Uint8Array } {
  if (bytes.length < 4) throw new Error(`binary envelope too short: ${bytes.length} bytes`);
  const metaLen = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength).getUint32(0, true);
  if (4 + metaLen > bytes.length) {
    throw new Error(`binary envelope meta length ${metaLen} exceeds ${bytes.length - 4} available bytes`);
  }
  const meta: unknown = JSON.parse(new TextDecoder().decode(bytes.subarray(4, 4 + metaLen)));
  return { meta, payload: bytes.subarray(4 + metaLen) };
}

/**
 * Normalize the result of a raw-bytes Tauri invoke. Over the real Tauri IPC an
 * ipc::Response arrives as an ArrayBuffer; over the Android foreground-service
 * bridge (JNI strings — see service_ipc.rs) the same response arrives as a
 * base64 JSON string. Call sites know which commands return bytes, so the
 * decode decision lives here, not in the transport.
 */
export function invokeResultToBytes(value: unknown): Uint8Array {
  if (value instanceof Uint8Array) return value;
  if (value instanceof ArrayBuffer) return new Uint8Array(value);
  if (typeof value === "string") {
    const bin = atob(value);
    const out = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
    return out;
  }
  throw new Error(`expected a binary invoke result (ArrayBuffer/Uint8Array/base64), got ${typeof value}`);
}
```

- [ ] **Step 4: Run TS test — expect PASS.** (Node ≥ 16 has global `atob`; vitest node env provides it.)

- [ ] **Step 5: Implement Rust with tests**

```rust
// src-tauri/src/binary_envelope.rs
//! Length-prefixed "meta JSON + payload bytes" envelope for raw IPC bodies.
//! Layout must match src/lib/binary-envelope.ts exactly:
//!   bytes 0..4    u32 little-endian = meta JSON byte length
//!   bytes 4..4+N  meta JSON (UTF-8)
//!   bytes 4+N..   payload

pub fn encode_envelope(meta_json: &str, payload: &[u8]) -> Vec<u8> {
    let meta = meta_json.as_bytes();
    let mut out = Vec::with_capacity(4 + meta.len() + payload.len());
    out.extend_from_slice(&(meta.len() as u32).to_le_bytes());
    out.extend_from_slice(meta);
    out.extend_from_slice(payload);
    out
}

pub fn decode_envelope(bytes: &[u8]) -> Result<(String, &[u8]), String> {
    if bytes.len() < 4 {
        return Err(format!("binary envelope too short: {} bytes", bytes.len()));
    }
    let meta_len = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    if 4 + meta_len > bytes.len() {
        return Err(format!(
            "binary envelope meta length {meta_len} exceeds {} available bytes",
            bytes.len() - 4
        ));
    }
    let meta = std::str::from_utf8(&bytes[4..4 + meta_len])
        .map_err(|e| format!("binary envelope meta is not UTF-8: {e}"))?
        .to_string();
    Ok((meta, &bytes[4 + meta_len..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_meta_and_payload() {
        let bytes = encode_envelope(r#"{"path":"/work/a.bin"}"#, &[0, 255, 128, 7]);
        let (meta, payload) = decode_envelope(&bytes).unwrap();
        assert_eq!(meta, r#"{"path":"/work/a.bin"}"#);
        assert_eq!(payload, &[0, 255, 128, 7]);
    }

    #[test]
    fn byte_layout_matches_ts_side() {
        let bytes = encode_envelope("{}", &[9]);
        assert_eq!(&bytes[0..4], &[2, 0, 0, 0]);
        assert_eq!(bytes[4], b'{');
        assert_eq!(bytes[6], 9);
    }

    #[test]
    fn empty_payload_round_trips() {
        let (meta, payload) = decode_envelope(&encode_envelope("{\"a\":1}", &[])).unwrap();
        assert_eq!(meta, "{\"a\":1}");
        assert!(payload.is_empty());
    }

    #[test]
    fn truncated_envelopes_are_rejected() {
        assert!(decode_envelope(&[1, 0]).is_err());
        assert!(decode_envelope(&[100, 0, 0, 0, b'{']).is_err());
    }
}
```

Add `mod binary_envelope;` to `src-tauri/src/lib.rs` alongside the existing `mod` lines.

- [ ] **Step 6: Run Rust tests — expect PASS.** `cd src-tauri && cargo test binary_envelope`

- [ ] **Step 7: Full check + commit.** `npm test && npm run build`, `cargo test`. `git add -A && git commit -m "feat(bridge): shared length-prefixed binary envelope codec (TS + Rust)"`

---

### Task 3: Rust byte fs commands (`fs_read_bytes`, `fs_write_bytes`)

New byte-only commands beside the old text ones (deletion happens in Task 7). Driver layer is already byte-oriented (`read_file → Vec<u8>`, `write_file(&[u8])`, `mkdir` = `create_dir_all`, `stat` already has `is_file`/`size`) — this task is only the command surface.

**Files:**
- Modify: `src-tauri/src/fs_bridge.rs` (add two commands + meta struct + tests)
- Modify: `src-tauri/src/lib.rs:69-70` region (register both commands in `generate_handler!`)

**Interfaces:**
- Produces: `fs_read_bytes(path: String) -> Result<tauri::ipc::Response, String>` (raw bytes out); `fs_write_bytes(request: tauri::ipc::Request<'_>) -> Result<(), String>` where the raw body is an envelope with meta `{"path": "..."}` and payload = file content. Both reject JS-only mounts with the same message as the existing commands; `fs_write_bytes` runs `enforce_approval` on the path exactly like `fs_write_file`.

- [ ] **Step 1: Write failing Rust tests** (in `fs_bridge.rs`'s `mod tests`; the command fns take `State` so test the extracted helpers):

```rust
    // --- fs_write_bytes envelope parsing ---

    #[test]
    fn write_bytes_meta_parses_path() {
        let envelope = crate::binary_envelope::encode_envelope(r#"{"path":"/work/x.bin"}"#, &[0, 255]);
        let (meta, content) = parse_write_bytes_envelope(&envelope).unwrap();
        assert_eq!(meta.path, "/work/x.bin");
        assert_eq!(content, &[0, 255]);
    }

    #[test]
    fn write_bytes_meta_rejects_missing_path() {
        let envelope = crate::binary_envelope::encode_envelope(r#"{}"#, &[]);
        assert!(parse_write_bytes_envelope(&envelope).is_err());
    }
```

- [ ] **Step 2: Run — expect FAIL** (`cargo test fs_bridge`; helper doesn't exist).

- [ ] **Step 3: Implement in `fs_bridge.rs`** (below `fs_write_file`):

```rust
#[derive(Deserialize, Debug)]
pub struct WriteBytesMeta {
    pub path: String,
}

pub(crate) fn parse_write_bytes_envelope(raw: &[u8]) -> Result<(WriteBytesMeta, &[u8]), String> {
    let (meta_json, content) = crate::binary_envelope::decode_envelope(raw)?;
    let meta: WriteBytesMeta =
        serde_json::from_str(&meta_json).map_err(|e| format!("fs_write_bytes meta: {e}"))?;
    Ok((meta, content))
}

/// Byte-only read: returns the file's raw bytes via `ipc::Response` (an
/// ArrayBuffer on the JS side). Replaces `fs_read_file`'s UTF-8-only read —
/// all text decoding now happens guest-side (binary-bridge design § 4.4).
#[tauri::command]
pub fn fs_read_bytes(
    registry: tauri::State<std::sync::Arc<crate::mount::FrozenMountRegistry>>,
    path: String,
) -> Result<tauri::ipc::Response, String> {
    let (entry, rel) = registry.match_path(&path).map_err(|e| e.to_string())?;
    match &entry.driver {
        crate::mount::DriverHandle::Rust(d) => d
            .read_file(&rel, &crate::mount::FsCallContext::default())
            .map(tauri::ipc::Response::new)
            .map_err(|e| e.to_string()),
        crate::mount::DriverHandle::Js { .. } => {
            Err(format!("path under JS-only mount '{}'; this Rust command cannot serve it", entry.prefix))
        }
    }
}

/// Byte-only write: the raw invoke body is a binary envelope (see
/// binary_envelope.rs) whose meta carries `{ path }` and whose payload is the
/// file content. Approval gating is identical to `fs_write_file`.
#[tauri::command]
pub fn fs_write_bytes(
    registry: tauri::State<std::sync::Arc<crate::mount::FrozenMountRegistry>>,
    store: State<ApprovalStore>,
    request: tauri::ipc::Request<'_>,
) -> Result<(), String> {
    let raw = match request.body() {
        tauri::ipc::InvokeBody::Raw(bytes) => bytes,
        tauri::ipc::InvokeBody::Json(_) => {
            return Err("fs_write_bytes expects a raw binary envelope body".into());
        }
    };
    let (meta, content) = parse_write_bytes_envelope(raw)?;
    enforce_approval(&store, &meta.path)?;
    let (entry, rel) = registry.match_path(&meta.path).map_err(|e| e.to_string())?;
    match &entry.driver {
        crate::mount::DriverHandle::Rust(d) => d
            .write_file(&rel, content, &crate::mount::FsCallContext::default())
            .map_err(|e| e.to_string()),
        crate::mount::DriverHandle::Js { .. } => {
            Err(format!("path under JS-only mount '{}'; this Rust command cannot serve it", entry.prefix))
        }
    }
}
```

Register in `src-tauri/src/lib.rs` next to `fs_bridge::fs_read_file`:

```rust
            fs_bridge::fs_read_bytes,
            fs_bridge::fs_write_bytes,
```

- [ ] **Step 4: Run — expect PASS.** `cargo test` (whole suite; also proves the command signatures compile — `Request<'_>` + `State` extraction is the least-exercised Tauri path here, so a compile failure at this step is the early warning the design § 8 asks for).

- [ ] **Step 5: Commit.** `git commit -am "feat(fs): byte-only fs_read_bytes/fs_write_bytes Tauri commands"`

---

### Task 4: JsHostApi v2 — QuickJS typed envelope, Node-style guest fs, byte host-api

The big contract change. After this task: the host-call bridge carries binary; the guest `fs` is the Node-`fs/promises` mirror; the fs path is byte-only end-to-end. `fetch` keeps its **old base64 semantics** through the new bridge (its binary conversion is Task 5) — only its call-shape glue changes.

**Files:**
- Modify: `src/agent/js-engine/types.ts` (JsHostApi v2 + JsDirEntry/JsStatResult; `JsFetchRequest`/`JsFetchResponse` unchanged this task)
- Modify: `src/agent/js-engine/quickjs-engine.ts` (host-call fn, `invokeHostMethod`, remove fs glue from setup script)
- Rename: `src/agent/js-engine/fetch-guest/` → `src/agent/js-engine/guest/` (`git mv`); update the `?guest` import in quickjs-engine.ts and the four `tests/fetch-guest-*.test.ts` import paths
- Create: `src/agent/js-engine/guest/host-call.ts` (shared guest-side call helper)
- Create: `src/agent/js-engine/guest/fs.ts` (guest fs surface)
- Modify: `src/agent/js-engine/guest/entry.ts` (install fs; adapt fetch to bridge v2, still base64-in-meta)
- Modify: `src/agent/js-engine/guest/codecs.ts` (add `utf8DecodeStrict`)
- Modify: `src/agent/js-engine/host-api.ts` (byte commands + envelope)
- Modify: `src/js-engine-worker/entry.ts` (`createRelayHostApi` method map)
- Modify: `src/agent/js-tool.ts:80` (description: new fs surface)
- Modify: `tests/e2e/fixtures/tauri-mock.ts` (add `fs_read_bytes`/`fs_write_bytes` stubs; keep old ones until Task 7)
- Tests modified: `tests/js-engine-quickjs.test.ts`, `tests/js-engine-worker-entry.test.ts`, `tests/js-engine-manager.test.ts`, `tests/js-engine-host-api.test.ts`, `tests/js-engine-protocol.test.ts`, `tests/js-engine-structural.test.ts`, `tests/js-engine-fetch.test.ts`, `tests/js-engine-fetch-wpt.test.ts`, `tests/fetch-guest-*.test.ts` (paths), `tests/e2e/javascript-tool.spec.ts` (fs API usage if any)
- Tests created: `tests/js-engine-fs-binary.test.ts`, `tests/fetch-guest-codecs.test.ts` additions for `utf8DecodeStrict`

**Interfaces:**
- Produces (types.ts):

```ts
export interface JsDirEntry {
  name: string;
  isDir: boolean;
  isFile: boolean;
}

export interface JsStatResult {
  isDir: boolean;
  isFile: boolean;
  size: number;
}

export interface JsHostApi {
  /** Raw bytes; all text decoding is guest-side (design § 4.4). */
  readFile(path: string): Promise<Uint8Array>;
  writeFile(path: string, data: Uint8Array): Promise<void>;
  readdir(path: string): Promise<JsDirEntry[]>;
  stat(path: string): Promise<JsStatResult>;
  exists(path: string): Promise<boolean>;
  /** Always recursive — the sandbox driver is create_dir_all. */
  mkdir(path: string): Promise<void>;
  glob(pattern: string, cwd?: string): Promise<string[]>;
  fetch(req: JsFetchRequest): Promise<JsFetchResponse>; // becomes binary in Task 5
}
```

- Produces (guest): `globalThis.fs` per the Global Constraints surface; `__pidroid_host_call` contract v2 (see Wire formats).
- Consumes: Task 2's envelope module, Task 3's Rust commands.

**Steps:**

- [ ] **Step 1: Write the failing engine-level binary fs test**

```ts
// tests/js-engine-fs-binary.test.ts
import { describe, expect, it } from "vitest";
import { QuickJsEngine } from "../src/agent/js-engine/quickjs-engine";
import type { JsHostApi } from "../src/agent/js-engine/types";

function makeHost(overrides: Partial<JsHostApi> = {}): JsHostApi {
  const notImpl = async (): Promise<never> => {
    throw new Error("not stubbed");
  };
  return {
    readFile: notImpl, writeFile: notImpl, readdir: notImpl, stat: notImpl,
    exists: notImpl, mkdir: notImpl, glob: notImpl, fetch: notImpl,
    ...overrides,
  };
}
const signal = () => new AbortController().signal;

describe("guest fs — binary bridge", () => {
  it("readFile with no encoding returns a Uint8Array, byte-exact incl. non-UTF-8", async () => {
    const host = makeHost({ readFile: async () => new Uint8Array([0, 255, 254, 1, 128]) });
    const r = await new QuickJsEngine().exec(
      `
      const bytes = await fs.readFile("/bin.dat");
      return { isU8: bytes instanceof Uint8Array, arr: Array.from(bytes) };
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.error).toBeUndefined();
    expect(JSON.parse(r.returnValue!)).toEqual({ isU8: true, arr: [0, 255, 254, 1, 128] });
  });

  it('readFile("utf8") decodes text; { encoding: "utf-8" } works too', async () => {
    const bytes = new TextEncoder().encode("héllo ✓");
    const host = makeHost({ readFile: async () => bytes });
    const r = await new QuickJsEngine().exec(
      `
      const a = await fs.readFile("/t.txt", "utf8");
      const b = await fs.readFile("/t.txt", { encoding: "utf-8" });
      return { a, b };
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(JSON.parse(r.returnValue!)).toEqual({ a: "héllo ✓", b: "héllo ✓" });
  });

  it('readFile("utf8") REJECTS invalid UTF-8 (no mojibake — design § 4.4)', async () => {
    const host = makeHost({ readFile: async () => new Uint8Array([0xff, 0xfe]) });
    const r = await new QuickJsEngine().exec(
      `
      try { await fs.readFile("/bad.bin", "utf8"); return "no throw"; }
      catch (e) { return e.name + ":" + e.message; }
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.returnValue).toContain("TypeError");
    expect(r.returnValue).toMatch(/UTF-8/);
  });

  it("writeFile sends bytes for Uint8Array/ArrayBuffer and UTF-8-encodes strings", async () => {
    const writes: Array<{ path: string; data: number[] }> = [];
    const host = makeHost({
      writeFile: async (path, data) => {
        writes.push({ path, data: Array.from(data) });
      },
    });
    const r = await new QuickJsEngine().exec(
      `
      await fs.writeFile("/a.bin", new Uint8Array([0, 255]));
      await fs.writeFile("/b.bin", new Uint8Array([7]).buffer);
      await fs.writeFile("/c.txt", "hé");
      return true;
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.error).toBeUndefined();
    expect(writes).toEqual([
      { path: "/a.bin", data: [0, 255] },
      { path: "/b.bin", data: [7] },
      { path: "/c.txt", data: [0x68, 0xc3, 0xa9] },
    ]);
  });

  it("readdir returns names, and Dirent-likes with { withFileTypes: true }", async () => {
    const host = makeHost({
      readdir: async () => [
        { name: "a.txt", isDir: false, isFile: true },
        { name: "sub", isDir: true, isFile: false },
      ],
    });
    const r = await new QuickJsEngine().exec(
      `
      const names = await fs.readdir("/");
      const ents = await fs.readdir("/", { withFileTypes: true });
      return { names, e0: [ents[0].name, ents[0].isFile(), ents[0].isDirectory()],
               e1: [ents[1].name, ents[1].isFile(), ents[1].isDirectory()] };
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(JSON.parse(r.returnValue!)).toEqual({
      names: ["a.txt", "sub"],
      e0: ["a.txt", true, false],
      e1: ["sub", false, true],
    });
  });

  it("stat exposes size/isFile()/isDirectory(); exists/mkdir/glob still work", async () => {
    const calls: string[] = [];
    const host = makeHost({
      stat: async () => ({ isDir: false, isFile: true, size: 42 }),
      exists: async () => true,
      mkdir: async (p) => {
        calls.push(`mkdir:${p}`);
      },
      glob: async () => ["x.txt"],
    });
    const r = await new QuickJsEngine().exec(
      `
      const s = await fs.stat("/f");
      await fs.mkdir("/d", { recursive: true });
      return { size: s.size, f: s.isFile(), d: s.isDirectory(),
               ex: await fs.exists("/f"), g: await fs.glob("*.txt") };
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(JSON.parse(r.returnValue!)).toEqual({ size: 42, f: true, d: false, ex: true, g: ["x.txt"] });
    expect(calls).toEqual(["mkdir:/d"]);
  });

  it("host errors still reject into catchable guest errors", async () => {
    const host = makeHost({
      readFile: async () => {
        throw new Error("ENOENT: nope");
      },
    });
    const r = await new QuickJsEngine().exec(
      `try { await fs.readFile("/gone"); return "no"; } catch (e) { return String(e.message || e); }`,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.returnValue).toContain("ENOENT");
  });
});
```

- [ ] **Step 2: Run — expect FAIL** (old string API).

- [ ] **Step 3: `git mv src/agent/js-engine/fetch-guest src/agent/js-engine/guest`**, update the import in `quickjs-engine.ts` (`./guest/entry.ts?guest`) and the `../src/agent/js-engine/fetch-guest/…` paths in `tests/fetch-guest-codecs.test.ts`, `tests/fetch-guest-headers.test.ts`, `tests/fetch-guest-messages.test.ts` (keep test file names).

- [ ] **Step 4: types.ts** — apply the JsHostApi v2 from Interfaces above (replace `JsDirEntry`, `JsStatResult`, `JsHostApi`; keep `JsFetchRequest`/`JsFetchResponse` as-is for now). `JsHostMethod` stays `keyof JsHostApi` (now includes `readdir`, not `readDir`).

- [ ] **Step 5: quickjs-engine.ts.** Replace `invokeHostMethod` with:

```ts
/** What a host call hands back to the VM: JSON-able meta and/or one binary body. */
interface HostCallOutcome {
  meta?: unknown;
  body?: Uint8Array;
}

async function invokeHostMethod(
  host: JsHostApi,
  method: JsHostMethod,
  args: unknown[],
  buffers: Uint8Array[],
): Promise<HostCallOutcome> {
  switch (method) {
    case "readFile":
      return { body: await host.readFile(args[0] as string) };
    case "writeFile": {
      const data = buffers[0];
      if (!data) throw new Error("writeFile host call is missing its data buffer");
      await host.writeFile(args[0] as string, data);
      return {};
    }
    case "readdir":
      return { meta: await host.readdir(args[0] as string) };
    case "stat":
      return { meta: await host.stat(args[0] as string) };
    case "exists":
      return { meta: await host.exists(args[0] as string) };
    case "mkdir":
      await host.mkdir(args[0] as string);
      return {};
    case "glob":
      return { meta: await host.glob(args[0] as string, (args[1] as string | null | undefined) ?? undefined) };
    case "fetch":
      return { meta: await host.fetch(args[0] as JsFetchRequest) };
    default: {
      const exhaustive: never = method;
      throw new Error(`unknown host method: ${String(exhaustive)}`);
    }
  }
}
```

Replace the `hostCallHandle` block in `installGlobals` with:

```ts
    // Host-call bridge v2: (method, argsJson, ...ArrayBuffers) in; a
    // { metaJson, body?: ArrayBuffer } object out. Buffers are copied out of
    // the VM before the arg handles die (getArrayBuffer returns a view into
    // the WASM heap that is only valid while its Lifetime is alive), and the
    // result body is copied back in via newArrayBuffer — the one unavoidable
    // memcpy per direction (design § 8).
    const hostCallHandle = ctx.newFunction(HOST_CALL_FN_NAME, (...handles) => {
      const [methodHandle, argsHandle, ...bufferHandles] = handles;
      const method = ctx.getString(methodHandle) as JsHostMethod;
      let args: unknown[] = [];
      try {
        args = JSON.parse(ctx.getString(argsHandle)) as unknown[];
      } catch {
        // Malformed args JSON can't happen from our own guest-side glue.
      }
      const buffers = bufferHandles.map((h) => {
        const lifetime = ctx.getArrayBuffer(h);
        try {
          return lifetime.value.slice(); // copy out of the WASM heap
        } finally {
          lifetime.dispose();
        }
      });
      const resultPromise: Promise<QuickJSHandle> = invokeHostMethod(host, method, args, buffers).then(
        ({ meta, body }) => {
          const obj = ctx.newObject();
          const metaStr = ctx.newString(JSON.stringify(meta === undefined ? null : meta));
          ctx.setProp(obj, "metaJson", metaStr);
          metaStr.dispose();
          if (body) {
            const tight =
              body.byteOffset === 0 && body.byteLength === body.buffer.byteLength
                ? body.buffer
                : body.buffer.slice(body.byteOffset, body.byteOffset + body.byteLength);
            const bodyHandle = ctx.newArrayBuffer(tight);
            ctx.setProp(obj, "body", bodyHandle);
            bodyHandle.dispose();
          }
          return obj;
        },
      );
      const deferred = ctx.newPromise(resultPromise);
      deferred.settled.then(() => ctx.runtime.executePendingJobs());
      return deferred.handle;
    });
```

Delete the `globalThis.fs = { … }` block from the setup `evalCode` string (keep the `console` wiring); the guest bundle now installs `fs`.

- [ ] **Step 6: Guest modules.**

```ts
// src/agent/js-engine/guest/host-call.ts
// Shared guest-side wrapper over the v2 host-call bridge installed by
// quickjs-engine.ts (installGlobals): metadata travels as JSON text, binary
// payloads as real ArrayBuffers. See the plan's "Wire formats".
export interface HostCallResult {
  meta: unknown;
  body?: ArrayBuffer;
}

type RawHostCall = (
  method: string,
  argsJson: string,
  ...buffers: ArrayBuffer[]
) => Promise<{ metaJson: string; body?: ArrayBuffer }>;

const RAW = (globalThis as unknown as { __pidroid_host_call: RawHostCall }).__pidroid_host_call;

export async function hostCall(
  method: string,
  args: unknown[],
  ...buffers: ArrayBuffer[]
): Promise<HostCallResult> {
  const res = await RAW(method, JSON.stringify(args), ...buffers);
  return { meta: JSON.parse(res.metaJson) as unknown, body: res.body };
}

/** Tight ArrayBuffer copy of any bytes-like value (for host-call buffer args). */
export function toTightArrayBuffer(data: Uint8Array): ArrayBuffer {
  return data.buffer.slice(data.byteOffset, data.byteOffset + data.byteLength) as ArrayBuffer;
}
```

```ts
// src/agent/js-engine/guest/fs.ts
// Guest fs surface — mirrors Node's fs/promises (async-only; Uint8Array, not
// Buffer). One readFile with an encoding option is the whole text-vs-binary
// story (design § 3). All text decode/encode happens here, guest-side; the
// host/Rust path is byte-only.
import { utf8DecodeStrict, utf8Encode } from "./codecs";
import { hostCall, toTightArrayBuffer } from "./host-call";

interface DirEntryMeta {
  name: string;
  isDir: boolean;
  isFile: boolean;
}
interface StatMeta {
  isDir: boolean;
  isFile: boolean;
  size: number;
}

function normalizeEncoding(options: unknown): "utf8" | null {
  const enc =
    typeof options === "string" ? options : (options as { encoding?: unknown } | null | undefined)?.encoding;
  if (enc == null) return null;
  const s = String(enc).toLowerCase();
  if (s === "utf8" || s === "utf-8") return "utf8";
  throw new TypeError('unsupported encoding: ' + String(enc) + ' (only "utf8" is supported)');
}

function dataToBytes(data: unknown): Uint8Array {
  if (typeof data === "string") return utf8Encode(data);
  if (data instanceof Uint8Array) return data;
  if (data instanceof ArrayBuffer) return new Uint8Array(data);
  if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
  throw new TypeError("writeFile data must be a string, Uint8Array, or ArrayBuffer");
}

export const fs = {
  readFile: async (path: string, options?: unknown): Promise<Uint8Array | string> => {
    const encoding = normalizeEncoding(options);
    const { body } = await hostCall("readFile", [path]);
    const bytes = new Uint8Array(body ?? new ArrayBuffer(0));
    return encoding ? utf8DecodeStrict(bytes) : bytes;
  },
  writeFile: async (path: string, data: unknown): Promise<void> => {
    await hostCall("writeFile", [path], toTightArrayBuffer(dataToBytes(data)));
  },
  readdir: async (path: string, options?: unknown): Promise<unknown[]> => {
    const entries = (await hostCall("readdir", [path])).meta as DirEntryMeta[];
    if ((options as { withFileTypes?: unknown } | null | undefined)?.withFileTypes) {
      return entries.map((e) => ({
        name: e.name,
        isDirectory: () => e.isDir,
        isFile: () => e.isFile,
      }));
    }
    return entries.map((e) => e.name);
  },
  stat: async (path: string): Promise<unknown> => {
    const s = (await hostCall("stat", [path])).meta as StatMeta;
    return { size: s.size, isDirectory: () => s.isDir, isFile: () => s.isFile };
  },
  exists: async (path: string): Promise<boolean> => (await hostCall("exists", [path])).meta as boolean,
  // The sandbox driver is create_dir_all, so mkdir is always recursive; the
  // options bag is accepted for Node-shape compatibility.
  mkdir: async (path: string, _options?: unknown): Promise<void> => {
    await hostCall("mkdir", [path]);
  },
  glob: async (pattern: string, cwd?: string): Promise<string[]> =>
    (await hostCall("glob", [pattern, cwd ?? null])).meta as string[],
};
```

In `guest/entry.ts`: import and install `fs` (`g.fs = fs;` next to the fetch installs), and adapt the fetch call to bridge v2 **without changing its base64 semantics yet**:

```ts
import { fs } from "./fs";
import { hostCall } from "./host-call";
// … (replace the HOST const and the raw call inside fetch())
  let raw: HostFetchResponse;
  try {
    raw = (await hostCall("fetch", [hostReq])).meta as HostFetchResponse;
  } catch (e) {
    // (unchanged TypeError wrapping)
  }
// … at the bottom:
g.fs = fs;
```

In `guest/codecs.ts`, add:

```ts
/**
 * Strict UTF-8 decode for fs.readFile(path, "utf8"): throws TypeError on any
 * malformed sequence (continuation errors, overlong forms, surrogates,
 * > U+10FFFF) instead of producing mojibake — matching web_fetch's
 * reject-non-UTF-8 policy (binary-bridge design § 4.4). utf8Decode (lossy)
 * remains for the WHATWG fetch text() surface.
 */
export function utf8DecodeStrict(bytes: Uint8Array): string {
  const fail = (at: number): never => {
    throw new TypeError(
      "invalid UTF-8 at byte offset " + at + " — read the file without an encoding to get its raw bytes",
    );
  };
  let out = "";
  let i = 0;
  while (i < bytes.length) {
    const start = i;
    const b0 = bytes[i++];
    if (b0 < 0x80) {
      out += String.fromCharCode(b0);
      continue;
    }
    let cp: number;
    let need: number;
    let min: number;
    if ((b0 & 0xe0) === 0xc0) { cp = b0 & 0x1f; need = 1; min = 0x80; }
    else if ((b0 & 0xf0) === 0xe0) { cp = b0 & 0x0f; need = 2; min = 0x800; }
    else if ((b0 & 0xf8) === 0xf0) { cp = b0 & 0x07; need = 3; min = 0x10000; }
    else return fail(start);
    if (i + need > bytes.length) return fail(start);
    for (let k = 0; k < need; k++) {
      const b = bytes[i++];
      if ((b & 0xc0) !== 0x80) return fail(start);
      cp = (cp << 6) | (b & 0x3f);
    }
    if (cp < min || cp > 0x10ffff || (cp >= 0xd800 && cp <= 0xdfff)) return fail(start);
    if (cp > 0xffff) {
      const v = cp - 0x10000;
      out += String.fromCharCode(0xd800 + (v >> 10), 0xdc00 + (v & 0x3ff));
    } else {
      out += String.fromCharCode(cp);
    }
  }
  return out;
}
```

- [ ] **Step 7: host-api.ts v2**

```ts
import { encodeBinaryEnvelope, invokeResultToBytes } from "../../lib/binary-envelope";
// …
export function createFsHostApi(invoke: InvokeFn): Omit<JsHostApi, "fetch"> {
  return {
    readFile: async (path) =>
      invokeResultToBytes(await invoke("fs_read_bytes", { path: resolvePath(path) })),

    writeFile: async (path, data) => {
      await invoke("fs_write_bytes", encodeBinaryEnvelope({ path: resolvePath(path) }, data));
    },

    readdir: async (path) => {
      const entries = await invoke<Array<{ name: string; is_dir: boolean; is_file: boolean }>>(
        "fs_readdir",
        { path: resolvePath(path) },
      );
      return entries.map((e): JsDirEntry => ({ name: e.name, isDir: e.is_dir, isFile: e.is_file }));
    },

    stat: async (path) => {
      const raw = await invoke<{ is_dir: boolean; is_file: boolean; size: number }>("fs_stat", {
        path: resolvePath(path),
      });
      return { isDir: raw.is_dir, isFile: raw.is_file, size: raw.size } satisfies JsStatResult;
    },

    exists: (path) => invoke<boolean>("fs_exists", { path: resolvePath(path) }),

    mkdir: async (path) => {
      await invoke("fs_mkdir", { path: resolvePath(path) });
    },

    glob: (pattern, cwd) =>
      walkFsTree(invoke, { cwd: resolvePath(cwd ?? VIRTUAL_CWD), pattern, limit: GLOB_RESULT_LIMIT }),
  };
}
```

- [ ] **Step 8: engine-worker relay** (`src/js-engine-worker/entry.ts` `createRelayHostApi`): rename `readDir` → `readdir`; other methods keep their generic `call(method, args)` shape — `Uint8Array` values inside `args`/`value` cross the MessagePort by structured clone:

```ts
    return {
      readFile: (path) => call("readFile", [path]),
      writeFile: (path, data) => call("writeFile", [path, data]),
      readdir: (path) => call("readdir", [path]),
      stat: (path) => call("stat", [path]),
      exists: (path) => call("exists", [path]),
      mkdir: (path) => call("mkdir", [path]),
      glob: (pattern, cwd) => call("glob", [pattern, cwd]),
      fetch: (req) => call("fetch", [req]),
    };
```

- [ ] **Step 9: Update existing tests and mocks.**
  - `tests/js-engine-quickjs.test.ts` `makeHost`: rename `readDir` → `readdir`; any fs-behavior tests move to the new API shapes (e.g. a stubbed `readFile` now returns `Uint8Array` — use `new TextEncoder().encode("…")`; guest assertions use `await fs.readFile(p, "utf8")`).
  - `tests/js-engine-worker-entry.test.ts` / `tests/js-engine-manager.test.ts` / `tests/js-engine-protocol.test.ts`: mechanical `readDir` → `readdir` renames plus JsHostApi mock shape updates.
  - `tests/js-engine-fetch.test.ts` / `tests/js-engine-fetch-wpt.test.ts`: unchanged semantics (fetch still base64-in-meta) — they should pass as-is; fix only compile errors from the JsHostApi mock shape (`readdir` rename, `readFile: async () => new Uint8Array()` style stubs).
  - `tests/js-engine-host-api.test.ts`: rewrite the `readFile`/`writeFile`/`readDir`/`stat` cases:

```ts
  it("readFile maps to fs_read_bytes and returns bytes", async () => {
    const invoke = vi.fn().mockResolvedValue(new Uint8Array([0, 255]).buffer);
    const host = createFsHostApi(invoke);
    const result = await host.readFile("work/foo.bin");
    expect(invoke).toHaveBeenCalledWith("fs_read_bytes", { path: "/work/foo.bin" });
    expect(Array.from(result)).toEqual([0, 255]);
  });

  it("writeFile sends a binary envelope to fs_write_bytes", async () => {
    const invoke = vi.fn().mockResolvedValue(undefined);
    const host = createFsHostApi(invoke);
    await host.writeFile("work/out.bin", new Uint8Array([1, 0, 255]));
    const [cmd, args] = invoke.mock.calls[0];
    expect(cmd).toBe("fs_write_bytes");
    const { meta, payload } = decodeBinaryEnvelope(args as Uint8Array);
    expect(meta).toEqual({ path: "/work/out.bin" });
    expect(Array.from(payload)).toEqual([1, 0, 255]);
  });

  it("readdir maps is_dir/is_file; stat maps size", async () => {
    const invoke = vi.fn().mockResolvedValue([{ name: "a", is_dir: false, is_file: true }]);
    const host = createFsHostApi(invoke);
    expect(await host.readdir("/w")).toEqual([{ name: "a", isDir: false, isFile: true }]);
    invoke.mockResolvedValue({ is_dir: true, is_file: false, size: 12 });
    expect(await host.stat("/w")).toEqual({ isDir: true, isFile: false, size: 12 });
  });
```

  - `tests/e2e/fixtures/tauri-mock.ts`: the mock is a **string** injected via `page.addInitScript` (see the file header) — it cannot import modules. Add these helpers inside the IIFE next to `fetchOriginOf` (they mirror `src/lib/binary-envelope.ts`; keep them in sync by hand):

```js
  // Inline mirrors of src/lib/binary-envelope.ts (this script cannot import).
  const te = (s) => new TextEncoder().encode(s);
  function encodeEnvelopeInline(meta, payload) {
    const metaBytes = te(JSON.stringify(meta));
    const out = new Uint8Array(4 + metaBytes.length + payload.length);
    new DataView(out.buffer).setUint32(0, metaBytes.length, true);
    out.set(metaBytes, 4);
    out.set(payload, 4 + metaBytes.length);
    return out;
  }
  function decodeEnvelopeInline(value) {
    const bytes = value instanceof Uint8Array ? value : new Uint8Array(value);
    const metaLen = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength).getUint32(0, true);
    const meta = JSON.parse(new TextDecoder().decode(bytes.subarray(4, 4 + metaLen)));
    return { meta, payload: bytes.subarray(4 + metaLen) };
  }
  // fsFiles now stores Uint8Array values; bytesOf tolerates legacy string seeds.
  const bytesOf = (v) => (typeof v === "string" ? te(v) : v);
```

    then change `fsFiles` seeding/reads accordingly and add:

```ts
      case "fs_read_bytes": {
        // MOCK_BUNDLED_README = the README string currently inlined in the
        // fs_read_file case — hoist it to a const inside the IIFE so both
        // cases share it until Task 7 deletes the old one.
        const rPath = String(args.path ?? "");
        if (rPath === "/assets/pi-coding-agent/README.md") return te(MOCK_BUNDLED_README).buffer;
        if (rPath.startsWith("/assets/pi-coding-agent/")) throw new Error("not found");
        if (fsFiles.has(rPath)) return bytesOf(fsFiles.get(rPath)).buffer.slice(0);
        throw new Error("ENOENT: " + rPath);
      }
      case "fs_write_bytes": {
        // args IS the raw envelope Uint8Array
        const { meta, payload } = decodeEnvelopeInline(args);
        const wPath = String(meta.path ?? "");
        if (wPath.startsWith("/assets/pi-coding-agent/")) throw new Error("mount is read-only");
        fsFiles.set(wPath, payload);
        return null;
      }
```

    (Keep `fs_read_file`/`fs_write_file` cases working — they now decode/encode via `TextDecoder`/`TextEncoder` against the byte store — until Task 7 removes them. `fs_stat` stub, if any spec needs it, returns `{ is_dir, is_file, size }`.)
  - `src/agent/js-tool.ts:80`: replace the fs list with
    `` `fs.{readFile,writeFile,readdir,stat,exists,mkdir,glob}` (Node fs/promises-style: `readFile(p)` → Uint8Array, `readFile(p, "utf8")` → string, `writeFile` accepts string/Uint8Array/ArrayBuffer, `readdir(p, {withFileTypes})`, `stat` → `{size, isFile(), isDirectory()}`) ``

- [ ] **Step 10: Run everything.** `npx vitest run tests/js-engine-fs-binary.test.ts` → PASS; `npm test` → PASS; `npm run build` → PASS. Then `PIDROID_PW_CHROMIUM_PATH=/opt/pw-browsers/chromium-<n>/chrome-linux/chrome npm run test:e2e` (javascript-tool spec must stay green).

- [ ] **Step 11: Commit.** `git commit -am "feat(js-engine): typed binary host-call bridge + Node-style byte fs surface"`

---

### Task 5: `net_fetch` off base64 (Rust + host + guest, one vertical slice)

**Files:**
- Modify: `src-tauri/src/net_fetch.rs` (envelope in/out; delete `body_text`/`body_base64`/`resolve_body`)
- Modify: `src/agent/js-engine/types.ts` (fetch types v2)
- Modify: `src/agent/js-engine/net-host-api.ts`
- Modify: `src/agent/js-engine/quickjs-engine.ts` (`invokeHostMethod` fetch arm)
- Modify: `src/agent/js-engine/guest/entry.ts` + `guest/messages.ts` (bytes body; delete `encodeBody`) + `guest/codecs.ts` (delete `bytesToBase64`/`base64ToBytes`)
- Modify: `src/js-engine-worker/entry.ts` (fetch relay passes body buffer)
- Tests: `tests/js-engine-fetch.test.ts` (rewrite mock host + add byte-exact binary test), `tests/js-engine-fetch-wpt.test.ts` (mock host shape), `tests/fetch-guest-messages.test.ts` (drop encodeBody cases), `tests/fetch-guest-codecs.test.ts` (drop base64 cases), `tests/e2e/fixtures/tauri-mock.ts` (`net_fetch` envelope), Rust tests in `net_fetch.rs`

**Interfaces:**
- Produces (types.ts) — replaces `JsFetchRequest`/`JsFetchResponse`:

```ts
/** Metadata half of the `fetch` host call (body bytes travel separately). */
export interface JsFetchRequestMeta {
  url: string;
  method?: string;
  headers: Array<[string, string]>;
  /** True when a request body buffer accompanies the call. */
  hasBody: boolean;
}

export interface JsFetchResponseMeta {
  status: number;
  statusText: string;
  url: string;
  headers: Array<[string, string]>;
  truncated: boolean;
}

export interface JsFetchResult {
  meta: JsFetchResponseMeta;
  body: Uint8Array;
}
```

and `JsHostApi.fetch` becomes `fetch(req: JsFetchRequestMeta, body?: Uint8Array): Promise<JsFetchResult>;`.

**Steps:**

- [ ] **Step 1: Failing engine test** — replace `tests/js-engine-fetch.test.ts`'s `mockHost` and add a binary-body test:

```ts
import type { JsHostApi, JsFetchRequestMeta, JsFetchResult } from "../src/agent/js-engine/types";

function mockHost(
  handler: (req: JsFetchRequestMeta, body?: Uint8Array) => JsFetchResult,
): JsHostApi {
  const notImpl = async (): Promise<never> => {
    throw new Error("not used");
  };
  return {
    readFile: notImpl, writeFile: notImpl, readdir: notImpl, stat: notImpl,
    exists: notImpl, mkdir: notImpl, glob: notImpl,
    fetch: async (req, body) => handler(req, body),
  };
}

const textResult = (body: string, over: Partial<JsFetchResult["meta"]> = {}): JsFetchResult => ({
  meta: { status: 200, statusText: "OK", url: "https://x.test/", headers: [], truncated: false, ...over },
  body: new TextEncoder().encode(body),
});
```

(rewrite the four existing cases onto these helpers — semantics identical), plus:

```ts
  it("carries binary bodies byte-exact in both directions — no base64 anywhere", async () => {
    let seen: { hasBody: boolean; bytes: number[] } | undefined;
    const host = mockHost((req, body) => {
      seen = { hasBody: req.hasBody, bytes: Array.from(body ?? []) };
      return {
        meta: { status: 200, statusText: "OK", url: req.url, headers: [], truncated: false },
        body: new Uint8Array([0, 255, 128, 1]),
      };
    });
    const r = await new QuickJsEngine().exec(
      `
      const res = await fetch("https://x.test/up", { method: "POST", body: new Uint8Array([7, 0, 250]) });
      return Array.from(new Uint8Array(await res.arrayBuffer()));
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.error).toBeUndefined();
    expect(JSON.parse(r.returnValue!)).toEqual([0, 255, 128, 1]);
    expect(seen).toEqual({ hasBody: true, bytes: [7, 0, 250] });
  });
```

- [ ] **Step 2: Run — expect FAIL.**

- [ ] **Step 3: Guest fetch** (`guest/entry.ts`): drop the `HostFetchResponse.bodyBase64` field for a `HostFetchResponseMeta` (status/statusText/url/headers/truncated); build the request via `bodyInitToBytes`:

```ts
import { hostCall, toTightArrayBuffer } from "./host-call";
import { Headers } from "./headers";
import { Request, Response, bodyInitToBytes } from "./messages";
// …
  const bodyBytes = req._bodyInit == null ? null : bodyInitToBytes(req._bodyInit);
  const hostReq = { url: req.url, method: req.method, headers, hasBody: bodyBytes !== null };
  let meta: HostFetchResponseMeta;
  let body: ArrayBuffer | undefined;
  try {
    const result = await (bodyBytes !== null
      ? hostCall("fetch", [hostReq], toTightArrayBuffer(bodyBytes))
      : hostCall("fetch", [hostReq]));
    meta = result.meta as HostFetchResponseMeta;
    body = result.body;
  } catch (e) {
    // (unchanged TypeError wrapping)
  }
  const res = new Response(new Uint8Array(body ?? new ArrayBuffer(0)), {
    status: meta.status, statusText: meta.statusText, headers: meta.headers,
    url: meta.url, redirected: meta.url !== req.url, type: "basic",
  });
  res.truncated = meta.truncated;
  return res;
```

In `guest/messages.ts`: `export` `bodyInitToBytes`, delete `encodeBody` and the `bytesToBase64` import. In `guest/codecs.ts`: delete `bytesToBase64`/`base64ToBytes` (+ `B64` tables) — the transport no longer knows base64 (design § 5); trim their cases from `tests/fetch-guest-codecs.test.ts` and `tests/fetch-guest-messages.test.ts` (replace `encodeBody` tests with `bodyInitToBytes` coverage: string → UTF-8, ArrayBuffer/view → bytes).

- [ ] **Step 4: Engine + relay.** `invokeHostMethod` fetch arm becomes:

```ts
    case "fetch":
      return host.fetch(args[0] as JsFetchRequestMeta, buffers[0]);
```

(`host.fetch` returns `JsFetchResult` = `{ meta, body }` — exactly a `HostCallOutcome`.) Relay (`js-engine-worker/entry.ts`): `fetch: (req, body) => call("fetch", [req, body])`.

- [ ] **Step 5: net-host-api.ts**

```ts
import { decodeBinaryEnvelope, encodeBinaryEnvelope, invokeResultToBytes } from "../../lib/binary-envelope";
import type { JsFetchRequestMeta, JsFetchResponseMeta, JsFetchResult, JsHostApi } from "./types";
// …
export function createNetHostApi(opts: CreateNetHostApiOptions): Pick<JsHostApi, "fetch"> {
  return {
    fetch: (req, body) =>
      opts.withApproval(async (): Promise<JsFetchResult> => {
        const envelope = encodeBinaryEnvelope(req, body ?? new Uint8Array(0));
        const raw = await opts.invoke("net_fetch", envelope);
        const { meta, payload } = decodeBinaryEnvelope(invokeResultToBytes(raw));
        return { meta: meta as JsFetchResponseMeta, body: payload };
      }, opts.requestUI),
  };
}
```

- [ ] **Step 6: Rust `net_fetch`.** Replace `NetFetchRequest`/`NetFetchResponse`/`resolve_body` with:

```rust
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
```

Command signature: `pub async fn net_fetch(store: State<'_, ApprovalStore>, request: tauri::ipc::Request<'_>) -> Result<tauri::ipc::Response, String>`. At the top:

```rust
    let raw = match request.body() {
        tauri::ipc::InvokeBody::Raw(bytes) => bytes,
        tauri::ipc::InvokeBody::Json(_) => {
            return Err("net_fetch expects a raw binary envelope body".into());
        }
    };
    let (meta_json, payload) = crate::binary_envelope::decode_envelope(raw)?;
    let req: NetFetchMeta =
        serde_json::from_str(&meta_json).map_err(|e| format!("net_fetch meta: {e}"))?;
    let body: Option<Vec<u8>> = req.has_body.then(|| payload.to_vec());
```

The redirect/approval loop is unchanged (including both 2B-limitation NOTEs). The return becomes:

```rust
        let meta = NetFetchResponseMeta { status: status.as_u16(), status_text, url: final_url, headers, truncated };
        let meta_json = serde_json::to_string(&meta).map_err(|e| e.to_string())?;
        return Ok(tauri::ipc::Response::new(crate::binary_envelope::encode_envelope(&meta_json, &buf)));
```

Remove `use base64::Engine as _;`. Update Rust tests: drop `request_body_fields_are_mutually_exclusive` and the base64 assertions; add:

```rust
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
```

- [ ] **Step 7: tauri-mock `net_fetch`** — `args` is now the raw envelope; decode with the inline helper, keep the approval-gate logic verbatim, return an encoded envelope `ArrayBuffer`:

```ts
      case "net_fetch": {
        const { meta: req } = decodeEnvelopeInline(args);
        const origin = fetchOriginOf(req.url);
        if (!grantedFetchOrigins.has(origin)) {
          const token = "e2e-fetch-token-" + nextApprovalTokenId++;
          pendingFetchApprovals.set(token, origin);
          throw new Error(`NeedsApproval:${token}:network_fetch:${origin}`);
        }
        const bodyText = "mock fetch body from " + origin;
        return encodeEnvelopeInline(
          { status: 200, statusText: "OK", url: String(req.url), headers: [["content-type", "text/plain"]], truncated: false },
          te(bodyText),
        ).buffer;
      }
```

- [ ] **Step 8: Run everything.** `npm test` (fetch + WPT suites green — WPT is the "surface unchanged" guard), `cargo test`, `npm run build`, then the e2e suite (`PIDROID_PW_CHROMIUM_PATH=… npm run test:e2e`).

- [ ] **Step 9: Commit.** `git commit -am "feat(fetch): binary envelope transport for net_fetch — base64 off the fetch path"`

---

### Task 6: Foreground-service bridge binary shims

The service WebView's IPC hop is JNI strings + `evaluateJavascript` — binary cannot cross it natively. Raw *responses* already ride the existing base64 arm in `service_ipc.rs`; this task adds the *request* direction and keeps it all documented in one place.

**Files:**
- Modify: `src/agent/service-tauri-internals.ts` (wrap binary args; export helper)
- Modify: `src-tauri/src/service_ipc.rs` (unwrap helper + use in `serviceInvoke`)
- Test: `tests/service-tauri-internals.test.ts` (extend), Rust tests in `service_ipc.rs`

**Interfaces:**
- Produces (TS): `wrapServiceInvokeArgs(args: unknown): string` — exported from `service-tauri-internals.ts`; binary args → `{"__pidroidRawBase64": "<b64>"}`, other args → `JSON.stringify(args)`, nullish → `"{}"`.
- Produces (Rust): `pub fn payload_to_invoke_body(value: serde_json::Value) -> Result<tauri::ipc::InvokeBody, String>` — **not** `#[cfg(target_os = "android")]`-gated, so `cargo test` covers it on the host.

- [ ] **Step 1: Failing TS test** (append to `tests/service-tauri-internals.test.ts`):

```ts
import { wrapServiceInvokeArgs } from "../src/agent/service-tauri-internals";

describe("wrapServiceInvokeArgs", () => {
  it("JSON-stringifies plain args and nullish args", () => {
    expect(wrapServiceInvokeArgs({ a: 1 })).toBe('{"a":1}');
    expect(wrapServiceInvokeArgs(undefined)).toBe("{}");
  });

  it("wraps Uint8Array/ArrayBuffer args as __pidroidRawBase64", () => {
    const wrapped = JSON.parse(wrapServiceInvokeArgs(new Uint8Array([0, 255, 1])));
    expect(Object.keys(wrapped)).toEqual(["__pidroidRawBase64"]);
    expect(atob(wrapped.__pidroidRawBase64).split("").map((c) => c.charCodeAt(0))).toEqual([0, 255, 1]);
    const wrapped2 = JSON.parse(wrapServiceInvokeArgs(new Uint8Array([7]).buffer));
    expect(atob(wrapped2.__pidroidRawBase64)).toBe("\x07");
  });

  it("handles large buffers without call-stack overflow", () => {
    const big = new Uint8Array(300_000).fill(65);
    const wrapped = JSON.parse(wrapServiceInvokeArgs(big));
    expect(atob(wrapped.__pidroidRawBase64).length).toBe(300_000);
  });
});
```

- [ ] **Step 2: Run — expect FAIL** (not exported).

- [ ] **Step 3: Implement in `service-tauri-internals.ts`** (above `invoke`, and use it inside `invoke` in place of the `argsJson` line):

```ts
/**
 * Serialize invoke args for the string-only Kotlin bridge. The JNI /
 * evaluateJavascript transport physically cannot carry binary, so a raw
 * binary invoke body (Uint8Array/ArrayBuffer — fs_write_bytes, net_fetch)
 * is base64-wrapped here and unwrapped to InvokeBody::Raw by
 * payload_to_invoke_body in service_ipc.rs. This is the ONE hop where
 * base64 legitimately survives the binary-bridge work (see
 * docs/superpowers/specs/2026-07-18-binary-bridge-fs-fetch-design.md,
 * implementation notes). Exported for unit tests.
 */
export function wrapServiceInvokeArgs(args: unknown): string {
  if (args instanceof Uint8Array || args instanceof ArrayBuffer) {
    const bytes = args instanceof Uint8Array ? args : new Uint8Array(args);
    let bin = "";
    const CHUNK = 0x8000; // String.fromCharCode arg-count limit safety
    for (let i = 0; i < bytes.length; i += CHUNK) {
      bin += String.fromCharCode(...bytes.subarray(i, i + CHUNK));
    }
    return JSON.stringify({ __pidroidRawBase64: btoa(bin) });
  }
  return args != null ? JSON.stringify(args) : "{}";
}
```

In `invoke()`: `const argsJson = wrapServiceInvokeArgs(args);` (replacing the old line and its comment).

- [ ] **Step 4: Failing Rust test** (new `#[cfg(test)] mod tests` in `service_ipc.rs`):

```rust
#[cfg(test)]
mod tests {
    use super::payload_to_invoke_body;
    use tauri::ipc::InvokeBody;

    #[test]
    fn unwraps_raw_base64_marker_to_raw_body() {
        let v: serde_json::Value = serde_json::json!({ "__pidroidRawBase64": "AP8B" });
        match payload_to_invoke_body(v).unwrap() {
            InvokeBody::Raw(bytes) => assert_eq!(bytes, vec![0, 255, 1]),
            other => panic!("expected Raw, got {other:?}"),
        }
    }

    #[test]
    fn passes_plain_json_through() {
        let v = serde_json::json!({ "path": "/x" });
        match payload_to_invoke_body(v.clone()).unwrap() {
            InvokeBody::Json(j) => assert_eq!(j, v),
            other => panic!("expected Json, got {other:?}"),
        }
    }

    #[test]
    fn invalid_base64_is_an_error() {
        let v = serde_json::json!({ "__pidroidRawBase64": "!!!" });
        assert!(payload_to_invoke_body(v).is_err());
    }
}
```

- [ ] **Step 5: Implement in `service_ipc.rs`** (top-level, no android cfg; add `use base64::Engine as _;` locally):

```rust
/// Unwrap the service-bridge binary shim: the string-only JNI transport
/// base64-wraps raw invoke bodies as {"__pidroidRawBase64": "..."} (see
/// wrapServiceInvokeArgs in service-tauri-internals.ts). Everything else is a
/// plain JSON payload.
pub fn payload_to_invoke_body(value: serde_json::Value) -> Result<tauri::ipc::InvokeBody, String> {
    if let serde_json::Value::Object(map) = &value {
        if map.len() == 1 {
            if let Some(serde_json::Value::String(b64)) = map.get("__pidroidRawBase64") {
                use base64::Engine as _;
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(b64)
                    .map_err(|e| format!("service_ipc: invalid raw-body base64: {e}"))?;
                return Ok(tauri::ipc::InvokeBody::Raw(bytes));
            }
        }
    }
    Ok(tauri::ipc::InvokeBody::Json(value))
}
```

In `serviceInvoke`, replace `body: InvokeBody::Json(payload_value),` with:

```rust
        body: match payload_to_invoke_body(payload_value) {
            Ok(b) => b,
            Err(e) => {
                deliver_direct_result(&call_id, false, &e);
                return;
            }
        },
```

- [ ] **Step 6: Run.** `npm test`, `cargo test`, `npm run build` — PASS.

- [ ] **Step 7: Commit.** `git commit -am "feat(service): base64 shim for raw invoke bodies over the string-only JNI bridge"`

---

### Task 7: Migrate remaining consumers; delete `fs_read_file`/`fs_write_file`

**Files:**
- Modify: `src/agent/execution-env-adapter.ts:96-134` (all five call sites)
- Modify: `src/agent/mount/layer-dispatcher.ts:29-30,75` (also fixes its latent binary corruption — the old code TextEncoder/TextDecoder round-tripped file bytes)
- Modify: `src/test-seam.ts:213-230` + `src/types/global.d.ts:237,245` (doc comments)
- Modify: `src-tauri/src/fs_bridge.rs` (delete `fs_read_file`, `fs_write_file`)
- Modify: `src-tauri/src/lib.rs:69-70` (unregister)
- Modify: `src-tauri/src/service_ipc.rs:50` (comment: command list)
- Modify: `tests/e2e/fixtures/tauri-mock.ts` (delete old cases)
- Tests: `tests/execution-env-adapter.test.ts`, `tests/layer-dispatcher.test.ts`, `tests/service-tauri-internals.test.ts` (update stubs/assertions to the byte commands)

**Interfaces:**
- Consumes: Task 2's `encodeBinaryEnvelope`/`invokeResultToBytes`, Task 3's commands.

- [ ] **Step 1: Update the unit tests first** (failing): in `tests/execution-env-adapter.test.ts` and `tests/layer-dispatcher.test.ts`, change every `fs_read_file` stub to `fs_read_bytes` resolving an `ArrayBuffer`/`Uint8Array` (e.g. `new TextEncoder().encode("content").buffer`) and every `fs_write_file` assertion to expect `("fs_write_bytes", <envelope>)` — assert via `decodeBinaryEnvelope` like Task 4's host-api test. Run: expect FAIL.

- [ ] **Step 2: Migrate the TS call sites.**

`execution-env-adapter.ts` (add `import { encodeBinaryEnvelope, invokeResultToBytes } from "../lib/binary-envelope";`):

```ts
  readonly readOps: ReadOperations = {
    readFile: async (absolutePath) => {
      const bytes = invokeResultToBytes(await invoke("fs_read_bytes", { path: tauriPath(absolutePath) }));
      return Buffer.from(bytes);
    },
    // access unchanged
  };

  // editOps.readFile: same as readOps.readFile
  // editOps.writeFile / writeOps.writeFile:
    writeFile: async (absolutePath, content) => {
      await invoke(
        "fs_write_bytes",
        encodeBinaryEnvelope({ path: tauriPath(absolutePath) }, new TextEncoder().encode(content)),
      );
    },

  // grepOps.readFile (returns string — pi's grep reads text):
    readFile: async (absolutePath): Promise<string> => {
      const bytes = invokeResultToBytes(await invoke("fs_read_bytes", { path: tauriPath(absolutePath) }));
      return new TextDecoder().decode(bytes);
    },
```

`layer-dispatcher.ts`:

```ts
    const result = await this.invokeFn("fs_read_bytes", { path });
    return invokeResultToBytes(result);
// …
    await this.invokeFn("fs_write_bytes", encodeBinaryEnvelope({ path }, content));
```

`test-seam.ts` (`invokeRead`/`invokeWrite` keep their names and string contracts — Android specs drive them; they now ride the byte commands; update their doc comments too):

```ts
  invokeRead: async (path: string): Promise<string> => {
    const bytes = invokeResultToBytes(await invoke("fs_read_bytes", { path }));
    return new TextDecoder().decode(bytes);
  },
  invokeWrite: async (path: string, content: string): Promise<void> => {
    await invoke("fs_write_bytes", encodeBinaryEnvelope({ path }, new TextEncoder().encode(content)));
  },
```

Update the `global.d.ts` doc comments to mention `fs_read_bytes`/`fs_write_bytes`.

- [ ] **Step 3: Delete the Rust text commands.** Remove `fs_read_file` and `fs_write_file` from `fs_bridge.rs`, their two lines from `lib.rs`'s `generate_handler!`, and update the `service_ipc.rs:50` comment (`fs_read_bytes, fs_write_bytes, fs_mkdir, …`). `base64` stays (`fs_copy_in` export path + service shim are not agent-transport base64).

- [ ] **Step 4: Delete the mock cases.** Remove `fs_read_file`/`fs_write_file` from `tests/e2e/fixtures/tauri-mock.ts`. Grep-verify no live references remain: `grep -rn "fs_read_file\|fs_write_file" src src-tauri/src tests` → only historical docs may match.

- [ ] **Step 5: Run everything.** `npm test`, `cargo test`, `npm run build`, `PIDROID_PW_CHROMIUM_PATH=… npm run test:e2e` — all PASS.

- [ ] **Step 6: Commit.** `git commit -am "refactor(fs): migrate all consumers to byte commands; delete fs_read_file/fs_write_file"`

---

### Task 8: Playwright E2E — binary round-trips through the real UI stack

Design § 6's E2E row: a seeded binary file read byte-exact; a binary fetch byte-exact; the approval flow untouched (existing specs already cover approval — keep them green, don't duplicate).

**Files:**
- Modify: `tests/e2e/javascript-tool.spec.ts` (add two specs; follow the file's existing send-program/read-result helpers)
- Modify: `tests/e2e/fixtures/tauri-mock.ts` (serve a binary body for a designated URL)

- [ ] **Step 1: Add a binary fixture to the mock.** In the `net_fetch` case, before the text default: if `String(req.url).endsWith("/binary.bin")`, return an envelope whose body is `new Uint8Array([0, 255, 128, 1, 254, 0, 7])` with `content-type: application/octet-stream`.

- [ ] **Step 2: Write the two specs** (mirroring the file's existing pattern for submitting a `javascript` tool program and asserting on the rendered result):

  - **fs binary round-trip:** program does
    ```js
    const src = new Uint8Array([0, 255, 254, 128, 1, 0, 7]);
    await fs.writeFile("/work/blob.bin", src);
    const back = await fs.readFile("/work/blob.bin");
    return { same: back.length === src.length && back.every((b, i) => b === src[i]), len: back.length };
    ```
    Assert the tool result contains `"same": true` and `"len": 7`.
  - **fetch binary byte-exact:** (origin pre-granted via the spec's existing approval-grant helper) program does
    ```js
    const res = await fetch("https://bin.test/binary.bin");
    return Array.from(new Uint8Array(await res.arrayBuffer()));
    ```
    Assert the result contains `[0,255,128,1,254,0,7]` (whitespace-insensitively).

- [ ] **Step 3: Run.** `PIDROID_PW_CHROMIUM_PATH=/opt/pw-browsers/chromium-<n>/chrome-linux/chrome npm run test:e2e` — new specs PASS, all existing specs stay green.

- [ ] **Step 4: Commit.** `git commit -am "test(e2e): binary fs and fetch round-trips through the javascript tool"`

---

### Task 9: Documentation + decision record

**Files:**
- Modify: `docs/architecture/security.md` (replace `fs_read_file`/`fs_write_file` mentions with the byte commands; note the envelope and that sandbox/approval enforcement is unchanged; update the `net_fetch` body description — no `body_base64`)
- Modify: `docs/superpowers/specs/2026-07-18-binary-bridge-fs-fetch-design.md` (append an "Implementation notes (2026-07-19)" section)
- Create: `docs/superpowers/decisions/2026-07-19-binary-envelope-not-channel.md`
- Modify: `AGENTS.md` (one new gotcha bullet)

- [ ] **Step 1: Spec implementation notes** — append to the design doc:
  - Delivered: rollout steps 1–4 + 6 (hop-3 marshaling, typed host-call envelope, byte fs commands + Node-style guest surface, binary `net_fetch`, deletion of the base64/text paths). Step 5 (2C streaming, cap removal) still deferred.
  - Deviations: (a) fetch bytes-out uses a length-prefixed envelope over `ipc::Response`, not a Channel — Channel `eval`s target the main webview and cannot reach the service WebView's callback registry, and the buffered first cut never needed streaming; (b) bytes-in metadata rides inside the envelope, not `Request` headers; (c) the foreground-service JNI bridge keeps a base64 shim both directions (string-only transport); (d) invalid-UTF-8 policy: reject (as recommended).
- [ ] **Step 2: Decision doc** — `2026-07-19-binary-envelope-not-channel.md`: context (design § 4.3 proposed Channel events), decision (envelope over raw invoke/Response), consequences (2C revisits streaming with a channel or protocol of its own; the envelope codec is the stable interchange), and the service-webview channel-routing finding that forced it.
- [ ] **Step 3: AGENTS.md gotcha** — add under "Critical gotchas":
  > **The foreground-service IPC bridge is string-only.** Binary invoke bodies/results (`fs_read_bytes`, `fs_write_bytes`, `net_fetch`) cross the JNI/`evaluateJavascript` hop base64-wrapped (`wrapServiceInvokeArgs` / `payload_to_invoke_body` / the `InvokeResponseBody::Raw` arm in `service_ipc.rs`); callers normalize with `invokeResultToBytes`. Don't "optimize away" the string checks in `invokeResultToBytes` — they are the service path.
- [ ] **Step 4: Grep-check** `docs/architecture/security.md` and `slash-commands.md`/test-infrastructure docs for stale `fs_read_file`/`body_base64` mentions; fix any found.
- [ ] **Step 5: Commit.** `git commit -am "docs: binary bridge implementation notes, envelope-not-channel decision, security.md update"`

---

### Task 10: Android emulator verification (mandatory)

Hop 3, the raw Tauri IPC bodies, and `ipc::Response`-as-ArrayBuffer only truly exercise on a device. This is the load-bearing verification (design § 6).

**Files:**
- Modify: `tests/android/javascript.spec.ts` (add a binary fs round-trip spec, mirroring SC1's structure)
- Modify: `tests/android/javascript-fetch.spec.ts` (add a binary-body fetch spec against the dev server, mirroring its existing spec structure)

- [ ] **Step 1: Emulator preflight.** `$HOME/Android/Sdk/platform-tools/adb devices`; if empty, start one (`emulator -list-avds`, `emulator -avd <name> -no-snapshot-load &`, `adb wait-for-device`). If genuinely impossible, **REPORT BLOCKED** — do not skip.
- [ ] **Step 2: Binary fs spec** (in `javascript.spec.ts`, same bootApp/tool-driving helpers as SC1): run a `javascript` tool program:

```js
const src = new Uint8Array([0, 255, 254, 128, 1, 0, 7, 66]);
await fs.writeFile("/work/android-bin.dat", src);
const back = await fs.readFile("/work/android-bin.dat");
const text = "héllo ✓";
await fs.writeFile("/work/android-txt.txt", text);
const textBack = await fs.readFile("/work/android-txt.txt", "utf8");
return { bytes: Array.from(back), textOk: textBack === text };
```

Assert the result contains `[0,255,254,128,1,0,7,66]` and `"textOk":true`.
- [ ] **Step 3: Binary fetch spec** (in `javascript-fetch.spec.ts`): the suite's dev server is reachable from the emulator via `adb reverse` (`http://localhost:1420`). Pick a static asset served by Vite (e.g. an entry from `/` — follow whatever URL the existing fetch spec uses), fetch it from the guest with `arrayBuffer()`, and return `{ status, len, head: Array.from(bytes.slice(0, 16)) }`; on the Node side fetch the same URL and assert `status === 200`, `len` equals Node's byte length, and `head` matches Node's first 16 bytes — byte-exactness across the whole real stack (guest → engine worker → agent worker → proxy → Tauri → Rust → back).
- [ ] **Step 4: Run the targeted specs.** `npm run test:android:build` (if the suite needs a fresh APK) then `npx vitest run tests/android/javascript.spec.ts tests/android/javascript-fetch.spec.ts --config vitest.android.config.ts` — PASS.
- [ ] **Step 5: Run the full Android suite.** `npm run test:android` — PASS (foreground-service spec exercises the service-bridge shim path).
- [ ] **Step 6: Commit.** `git commit -am "test(android): binary fs + fetch round-trips on device"`

---

## Final verification (before reporting done)

- [ ] `npm test` — green
- [ ] `cargo test` (from `src-tauri/`) — green
- [ ] `npm run build` — green
- [ ] `PIDROID_PW_CHROMIUM_PATH=… npm run test:e2e` — green
- [ ] `npm run test:android` — green (or BLOCKED reported with reason)
- [ ] `grep -rn "bodyBase64\|body_base64" src src-tauri/src` → no live-code matches
- [ ] `grep -rn "fs_read_file\|fs_write_file" src src-tauri/src tests` → no live-code matches
- [ ] Push: `git push -u origin claude/js-fetch-binary-transport-sf5hxh`
