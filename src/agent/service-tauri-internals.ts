// __TAURI_INTERNALS__ stub for the service WebView (Phase 6 Task 5c).
//
// This module is imported ONLY by agent-only-entry.ts (the page loaded in
// AgentService's hidden WebView). The normal app WebView has __TAURI_INTERNALS__
// injected by Wry; the service WebView does not — this stub fills that gap.
//
// ## How it works
//
// The stub installs window.__TAURI_INTERNALS__ with an invoke() implementation
// that:
//   1. Reads window.__SERVICE_INVOKE_KEY__ (injected by AgentService.onCreate
//      via evaluateJavascript after the page loads).
//   2. Generates a unique callId.
//   3. Stores a pending { resolve, reject } in the pendingCalls map.
//   4. Calls window.__tauriBridge.invoke(callId, cmd, JSON.stringify(args))
//      — the JavascriptInterface registered by AgentService.TauriIpcBridge.
//   5. When the result arrives via window.__tauriServiceCallback(callId, ok, json),
//      the pending Promise is resolved or rejected.
//
// ## Callback support (transformCallback / runCallback)
//
// Tauri Channel objects use transformCallback/runCallback for streaming results
// (e.g. llm_request). The stub implements these with a simple counter-based
// map, matching worker-tauri-proxy.ts's approach. Channel callbacks are called
// directly from runCallback when the main WebView fires them.
//
// ## Security
//
// The __SERVICE_INVOKE_KEY__ is the Tauri per-launch invoke key. It is only
// injected into the service WebView by our own Kotlin code (AgentService), not
// accessible to arbitrary third-party web content. The security boundary remains
// in Rust (fs_bridge sandbox, approval_policy, LLM allowlist).

type InvokeOptions = Record<string, unknown> | undefined;
type PendingCall = {
  resolve: (value: unknown) => void;
  reject: (err: Error) => void;
};
type CallbackFn = (data: unknown) => void;

// Pending invoke() calls waiting for __tauriServiceCallback.
const pendingCalls = new Map<string, PendingCall>();

// Registered transformCallback handlers (for Channel streaming).
let callbackIdCounter = 1;
const registeredCallbacks = new Map<number, CallbackFn>();

/**
 * parseTauriCommand: split a Tauri command string into { plugin, command }.
 *
 * Examples:
 *   "plugin:stronghold|load"  → { plugin: "stronghold", command: "load" }
 *   "fs_read_bytes"           → { plugin: "", command: "fs_read_bytes" }
 *
 * This is the same parsing Tauri does internally in Webview::on_message.
 * The parsed values are NOT sent over the wire — the full original cmd string
 * is used as-is in the IPC message JSON.
 */
export function parseTauriCommand(cmd: string): { plugin: string; command: string } {
  if (cmd.startsWith("plugin:")) {
    const rest = cmd.slice("plugin:".length);
    const pipeIdx = rest.indexOf("|");
    if (pipeIdx >= 0) {
      return { plugin: rest.slice(0, pipeIdx), command: rest.slice(pipeIdx + 1) };
    }
    return { plugin: rest, command: "" };
  }
  return { plugin: "", command: cmd };
}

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

/**
 * Get the Tauri invoke key injected by AgentService.
 *
 * Returns the key, or throws if it hasn't been injected yet (startup race).
 * In practice the key is always available by the time any IPC call is made
 * because agent-only-entry.ts waits for the page's DOMContentLoaded before
 * the worker is spawned.
 */
function getInvokeKey(): string {
  const key = (globalThis as unknown as { __SERVICE_INVOKE_KEY__?: string }).__SERVICE_INVOKE_KEY__;
  if (!key) {
    throw new Error(
      "[service-tauri-internals] __SERVICE_INVOKE_KEY__ not yet injected by AgentService. " +
        "This is a startup race — ensure the page is fully loaded before invoking commands.",
    );
  }
  return key;
}

function invoke<T>(cmd: string, args?: unknown, _options?: InvokeOptions): Promise<T> {
  const callId = crypto.randomUUID();

  return new Promise<T>((resolve, reject) => {
    pendingCalls.set(callId, {
      resolve: (v) => resolve(v as T),
      reject,
    });

    // Validate the bridge is available. It should always be since
    // addJavascriptInterface is called before loadUrl in AgentService.
    const bridge = (globalThis as unknown as { __tauriBridge?: { invoke: (callId: string, cmd: string, argsJson: string) => void } }).__tauriBridge;
    if (!bridge) {
      pendingCalls.delete(callId);
      reject(new Error("[service-tauri-internals] window.__tauriBridge not available"));
      return;
    }

    // Ensure the invoke key is ready before forwarding to the bridge.
    // getInvokeKey() throws if __SERVICE_INVOKE_KEY__ is not yet injected (startup
    // race). The return value is not used here — the Kotlin TauriIpcBridge embeds
    // the key into the IPC message on its side. This call is a fail-fast guard.
    try {
      getInvokeKey();
    } catch (err) {
      pendingCalls.delete(callId);
      reject(err as Error);
      return;
    }

    // Serialize args, rewriting any Channel objects to their IPC form
    // (__CHANNEL__:id strings). The args are sent as the "payload" field.
    const argsJson = wrapServiceInvokeArgs(args);

    // Log for debugging (stripped in release via tree-shaking).
    // TODO: Remove or gate behind a debug flag once 5c is stable.
    console.log(`[service-tauri-internals] invoke callId=${callId} cmd=${cmd}`);

    bridge.invoke(callId, cmd, argsJson);
  });
}

function transformCallback(callback?: CallbackFn, once = false): number {
  const id = callbackIdCounter++;
  const handler: CallbackFn = once
    ? (data) => {
        registeredCallbacks.delete(id);
        callback?.(data);
      }
    : callback ?? (() => undefined);
  registeredCallbacks.set(id, handler);
  return id;
}

function runCallback(id: number, data: unknown): void {
  registeredCallbacks.get(id)?.(data);
}

function unregisterCallback(id: number): void {
  registeredCallbacks.delete(id);
}

function convertFileSrc(filePath: string, protocol = "asset"): string {
  const path = encodeURIComponent(filePath);
  return `${protocol}://localhost/${path}`;
}

// Install __TAURI_INTERNALS__ on the page's global if it isn't already present.
// (Wry may have injected it already in a non-service context — don't overwrite.)
if (!(globalThis as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__) {
  (globalThis as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
    invoke,
    transformCallback,
    runCallback,
    unregisterCallback,
    convertFileSrc,
    callbacks: registeredCallbacks, // mirrors worker-tauri-proxy.ts internals shape
    plugins: {
      path: { sep: "/", delimiter: ":" },
    },
  };
}

// Install the global callback handler that AgentService calls via evaluateJavascript:
//   window.__tauriServiceCallback(callId, ok, resultJson)
//
// This resolves/rejects the pending invoke() Promise for the given callId.
(globalThis as unknown as {
  __tauriServiceCallback: (callId: string, ok: boolean, resultJson: string) => void;
}).__tauriServiceCallback = (callId: string, ok: boolean, resultJson: string) => {
  const pending = pendingCalls.get(callId);
  if (!pending) {
    console.warn(`[service-tauri-internals] __tauriServiceCallback: no pending call for callId=${callId}`);
    return;
  }
  pendingCalls.delete(callId);

  if (ok) {
    let value: unknown;
    try {
      value = JSON.parse(resultJson);
    } catch {
      // Tauri returned a non-JSON body — treat as a raw string.
      value = resultJson;
    }
    pending.resolve(value);
  } else {
    pending.reject(new Error(resultJson));
  }
};

export {};
