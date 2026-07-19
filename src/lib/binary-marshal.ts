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
