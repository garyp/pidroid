// Engine-agnostic types for the `javascript` tool: the JsEngine swap seam,
// the four-message (+ abort) engine-worker wire protocol, and the shared
// resource-limit constants. Platform-agnostic — imported by the agent
// worker, the engine worker, and tests. See
// docs/superpowers/specs/2026-07-14-javascript-tool-design.md §2.

// ---------------------------------------------------------------------------
// Limits
// ---------------------------------------------------------------------------

/** Default VM deadline when the tool call omits `timeout`, in ms. */
export const DEFAULT_TIMEOUT_MS = 60_000;
/** Hard cap on the `timeout` parameter, in ms. */
export const MAX_TIMEOUT_MS = 300_000;
/** Watchdog wall-clock grace added on top of `timeout` before a hard terminate+respawn. */
export const WATCHDOG_GRACE_MS = 5_000;
/** How long an abort waits for the engine to settle before a terminate fallback. */
export const ABORT_TERMINATE_FALLBACK_MS = 2_000;
/** Per-context engine memory limit, in bytes. */
export const ENGINE_MEMORY_LIMIT_BYTES = 64 * 1024 * 1024;
/** Cap on captured output PER STREAM (stdout, stderr), in bytes (UTF-16 code units). */
export const OUTPUT_CAP_BYTES = 64 * 1024;
/**
 * Minimum wall-clock gap between streamed output flushes, in ms. Console output
 * from a tight guest loop can fire thousands of times a second; the engine
 * batches appends and posts at most one `js_stream` message per interval so the
 * live UI updates smoothly without flooding the cross-thread channel.
 */
export const STREAM_FLUSH_INTERVAL_MS = 100;
/** Global cap on concurrently-live engine workers (across all agents). */
export const MAX_ENGINE_WORKERS = 2;
/** Idle teardown: terminate an agent's engine worker after this long unused. */
export const IDLE_TEARDOWN_MS = 5 * 60_000;

// ---------------------------------------------------------------------------
// The JsEngine interface — the swap seam. Everything above this interface
// (tool, prompt, gating, manager) is engine-agnostic; the v1 JsEngine
// implementation is the only module in this directory that imports the
// underlying VM package directly.
// ---------------------------------------------------------------------------

export interface JsExecResult {
  /** Everything written to `console.log` (Unix stdout), in call order. */
  stdout: string;
  /** Everything written to `console.warn`/`console.error` (Unix stderr), in call order. */
  stderr: string;
  /**
   * JSON-serialized completion value produced by the program's `return <value>;`,
   * or undefined if the program returned nothing. Kept distinct from stdout and
   * stderr so callers can present the three independently.
   */
  returnValue?: string;
  error?: string;
}

/**
 * An incremental slice of console output emitted while a program runs, so the
 * caller can render live output for long-running tasks. `stdout` and `stderr`
 * each hold only the text appended since the previous delta (a delta, not a
 * snapshot); either may be empty.
 */
export interface JsOutputDelta {
  stdout: string;
  stderr: string;
}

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

/**
 * Metadata half of the `fetch` host call (matches Rust NetFetchMeta) — body
 * bytes travel separately, never inline as base64 (design § 5).
 */
export interface JsFetchRequestMeta {
  url: string;
  method?: string;
  headers: Array<[string, string]>;
  /** True when a request body buffer accompanies the call. */
  hasBody: boolean;
  /**
   * WHATWG RequestRedirect: `"follow"` (default) | `"manual"` | `"error"`.
   * Threaded to Rust's NetFetchMeta.redirect; absent → follow.
   */
  redirect?: string;
  /**
   * WHATWG RequestMode / RequestCredentials — recorded on the wire for
   * completeness but no-ops on the native transport (no browser origin model /
   * cookie jar). See net_fetch.rs `fetch_with_approval`.
   */
  mode?: string;
  credentials?: string;
}

/** Response metadata from `net_fetch` (matches Rust NetFetchResponseMeta). */
export interface JsFetchResponseMeta {
  status: number;
  statusText: string;
  url: string;
  headers: Array<[string, string]>;
  truncated: boolean;
  /** `"basic"` normally; `"opaqueredirect"` for a manual-mode redirect. */
  responseType: string;
}

/** Full `fetch` host-call result: metadata plus the response body bytes. */
export interface JsFetchResult {
  meta: JsFetchResponseMeta;
  body: Uint8Array;
}

/**
 * Response metadata from `net_fetch_open` (matches Rust NetFetchOpenMeta) —
 * headers/status are known up front, before any body byte is read; no
 * payload accompanies this call (Phase 2C streaming addendum to the binary-
 * bridge design).
 */
export interface JsFetchOpenMeta {
  streamId: number;
  status: number;
  statusText: string;
  url: string;
  redirected: boolean;
  responseType: string;
  headers: Array<[string, string]>;
}

/** One coalesced slice from `net_fetch_read`: `chunk` is empty and `done` is true at EOF. */
export interface JsFetchReadResult {
  chunk: Uint8Array;
  done: boolean;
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
  /**
   * Buffered, one-shot fetch. The guest fetch() no longer uses this (it went
   * to fetchOpen/fetchRead/fetchAbort in Phase 2C), but it is RETAINED: the
   * `web_fetch` extension calls it directly (worker.ts webFetchFactory), so
   * this is not dead code.
   */
  fetch(req: JsFetchRequestMeta, body?: Uint8Array): Promise<JsFetchResult>;
  /** Opens a streamed fetch: approval-gated (may return a NeedsApproval, like `fetch`). */
  fetchOpen(req: JsFetchRequestMeta, body?: Uint8Array): Promise<JsFetchOpenMeta>;
  /**
   * Pulls the next coalesced slice from an already-open stream. NOT approval-
   * gated — approval already happened at fetchOpen time, once per origin.
   */
  fetchRead(streamId: number, maxBytes?: number): Promise<JsFetchReadResult>;
  /** Aborts and discards a stream. Idempotent; NOT approval-gated. */
  fetchAbort(streamId: number): Promise<void>;
}

/** Method names on JsHostApi — also the wire-level discriminator for js_host_call. */
export type JsHostMethod = keyof JsHostApi;

export interface JsExecOptions {
  host: JsHostApi;
  /** VM deadline in ms, already clamped to [0, MAX_TIMEOUT_MS] by the caller. */
  timeout: number;
  signal: AbortSignal;
  /**
   * Optional streaming hook. Called with incremental console output (throttled
   * to STREAM_FLUSH_INTERVAL_MS) while the program runs, so long-running tasks
   * can surface output live instead of only at completion. Never called after
   * exec() resolves.
   */
  onOutput?: (delta: JsOutputDelta) => void;
}

export interface JsEngine {
  exec(code: string, opts: JsExecOptions): Promise<JsExecResult>;
}

// ---------------------------------------------------------------------------
// Engine-worker wire protocol. Spawned via a dedicated engine worker
// (src/js-engine-worker/entry.ts); js_host_call/js_host_result relay fs.*
// calls back to the agent worker, which fulfills them via a JsHostApi backed
// by Tauri's fs_bridge. js_stream carries incremental console output for the
// live UI; js_result carries the final authoritative output.
// ---------------------------------------------------------------------------

/** engine worker <- agent worker: run a program with a VM deadline. */
export interface JsRunMessage {
  kind: "js_run";
  id: number;
  code: string;
  timeout: number;
}

/** engine worker -> agent worker: the finished (or failed) run. */
export interface JsResultMessage {
  kind: "js_result";
  id: number;
  /** Full captured stdout (may include the truncation marker). */
  stdout: string;
  /** Full captured stderr (may include the truncation marker). */
  stderr: string;
  /** JSON-serialized completion value, or undefined if the program returned nothing. */
  returnValue?: string;
  error?: string;
}

/**
 * engine worker -> agent worker: incremental console output while a run is
 * in flight. `stdout`/`stderr` are deltas (text appended since the previous
 * stream/result message), not snapshots — the agent worker accumulates them.
 * Best-effort and id-correlated; the authoritative full output is on js_result.
 */
export interface JsStreamMessage {
  kind: "js_stream";
  id: number;
  stdout: string;
  stderr: string;
}

/** engine worker -> agent worker: fulfill a JsHostApi call. */
export interface JsHostCallMessage {
  kind: "js_host_call";
  id: number;
  method: JsHostMethod;
  args: unknown[];
}

/** engine worker <- agent worker: the result of a relayed host call. */
export interface JsHostResultMessage {
  kind: "js_host_result";
  id: number;
  value?: unknown;
  error?: string;
}

/** engine worker <- agent worker: abort the in-flight run (id-correlated). */
export interface JsAbortMessage {
  kind: "js_abort";
  id: number;
}

export type JsEngineWireMessage =
  | JsRunMessage
  | JsResultMessage
  | JsStreamMessage
  | JsHostCallMessage
  | JsHostResultMessage
  | JsAbortMessage;

const WIRE_KINDS = new Set<JsEngineWireMessage["kind"]>([
  "js_run",
  "js_result",
  "js_stream",
  "js_host_call",
  "js_host_result",
  "js_abort",
]);

/**
 * Parse a value that arrived over a MessagePort into a known wire message,
 * or `undefined` if it isn't one of the four (+ abort) shapes. Callers should
 * ignore `undefined` rather than throw — other, unrelated messages may share
 * the same port (see `src/lib/worker-tauri-host.ts`'s `__tauri` proxy
 * messages for the analogous tool-worker pattern).
 */
export function parseJsEngineWireMessage(data: unknown): JsEngineWireMessage | undefined {
  if (typeof data !== "object" || data === null) return undefined;
  const kind = (data as { kind?: unknown }).kind;
  if (typeof kind !== "string" || !WIRE_KINDS.has(kind as JsEngineWireMessage["kind"])) return undefined;
  return data as JsEngineWireMessage;
}
