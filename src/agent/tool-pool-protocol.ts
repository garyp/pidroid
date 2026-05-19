// src/agent/tool-pool-protocol.ts
// Shared types between ToolPool (agent worker) and tool-worker/entry.ts.

export interface ToolRunRequest {
  type: "run";
  runId: string;
  module: WebAssembly.Module;
  args: readonly string[];
  env: Readonly<Record<string, string>>;
  stdin: Uint8Array;
  cwd: string;
  /** Preopens map: virtual path → "memfs" | "tauri". */
  preopens: Readonly<Record<string, "memfs" | "tauri">>;
  /**
   * Optional map of named child WASM modules available for subprocess spawning
   * (Phase 3c/T5). Keyed by module name (e.g. "coreutils.wasm"). When wash calls
   * wasi_ext_spawn, the handler instantiates the child module inline in the same
   * worker thread rather than spawning a new Worker — simpler and avoids the
   * inter-worker port-transfer complexity on Android.
   */
  childModules?: Readonly<Record<string, WebAssembly.Module>>;
}

export type ToolWorkerMessage =
  | { type: "stdout"; runId: string; chunk: Uint8Array }
  | { type: "stderr"; runId: string; chunk: Uint8Array }
  | { type: "done"; runId: string; exitCode: number }
  | { type: "crashed"; runId: string; error: string };

export interface ToolRunResult {
  stdout: Uint8Array;
  stderr: Uint8Array;
  exitCode: number | null;
  killed?: "timeout" | "aborted";
}
