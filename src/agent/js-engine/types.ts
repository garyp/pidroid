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
/** Cap on captured console + completion-value output, in bytes (UTF-16 code units). */
export const OUTPUT_CAP_BYTES = 64 * 1024;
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
  output: string;
  error?: string;
}

export interface JsDirEntry {
  name: string;
  isDir: boolean;
}

export interface JsStatResult {
  isDir: boolean;
}

export interface JsHostApi {
  readFile(path: string): Promise<string>;
  writeFile(path: string, content: string): Promise<void>;
  readDir(path: string): Promise<JsDirEntry[]>;
  stat(path: string): Promise<JsStatResult>;
  exists(path: string): Promise<boolean>;
  mkdir(path: string): Promise<void>;
  glob(pattern: string, cwd?: string): Promise<string[]>;
}

/** Method names on JsHostApi — also the wire-level discriminator for js_host_call. */
export type JsHostMethod = keyof JsHostApi;

export interface JsExecOptions {
  host: JsHostApi;
  /** VM deadline in ms, already clamped to [0, MAX_TIMEOUT_MS] by the caller. */
  timeout: number;
  signal: AbortSignal;
}

export interface JsEngine {
  exec(code: string, opts: JsExecOptions): Promise<JsExecResult>;
}

// ---------------------------------------------------------------------------
// Engine-worker wire protocol — four message shapes plus js_abort, total.
// Spawned via a dedicated engine worker (src/js-engine-worker/entry.ts);
// js_host_call/js_host_result relay fs.* calls back to the agent worker,
// which fulfills them via a JsHostApi backed by Tauri's fs_bridge.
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
  output: string;
  error?: string;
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
  | JsHostCallMessage
  | JsHostResultMessage
  | JsAbortMessage;

const WIRE_KINDS = new Set<JsEngineWireMessage["kind"]>([
  "js_run",
  "js_result",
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
