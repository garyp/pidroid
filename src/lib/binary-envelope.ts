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

/** Chunked btoa: String.fromCharCode has an argument-count limit. */
export function bytesToBase64(bytes: Uint8Array): string {
  let bin = "";
  const CHUNK = 0x8000;
  for (let i = 0; i < bytes.length; i += CHUNK) {
    bin += String.fromCharCode(...bytes.subarray(i, i + CHUNK));
  }
  return btoa(bin);
}

// Both the Android system WebView and its workers carry "Android" in the UA;
// desktop WebKitGTK/WebView2 and the Node/Playwright test environments don't.
const IS_ANDROID_WEBVIEW = typeof navigator !== "undefined" && /android/i.test(navigator.userAgent);

/**
 * Prepare a binary invoke body for `invoke(cmd, body)`.
 *
 * On desktop the bytes go through as a genuine raw body (`InvokeBody::Raw`,
 * zero re-encoding). On Android, Tauri's IPC cannot POST raw bodies
 * (`shouldInterceptRequest` exposes no request body) and its postMessage
 * fallback would stringify a bare Uint8Array into a ~4x-size JSON number
 * array — so wrap it as the `{"__pidroidRawBase64": ...}` marker (~1.33x)
 * instead. Rust's `invoke_body_bytes` (binary_envelope.rs) is the single
 * unwrap point for both forms, on both the main-webview and the
 * foreground-service paths. `isAndroid` is injectable for tests only.
 */
export function wrapBinaryInvokeBody(
  bytes: Uint8Array,
  isAndroid: boolean = IS_ANDROID_WEBVIEW,
): Uint8Array | { __pidroidRawBase64: string } {
  if (!isAndroid) return bytes;
  return { __pidroidRawBase64: bytesToBase64(bytes) };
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
