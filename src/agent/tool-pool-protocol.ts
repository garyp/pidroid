// src/agent/tool-pool-protocol.ts
// Shared types between ToolPool (agent worker) and tool-worker/entry.ts.

import type { MemFsSnapshot } from "./wasi-fs-memfs";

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
   * (Phase 3c/T5). Keyed by module name (e.g. "coreutils.wasm"). The spawn
   * handler retrieves the module by name from this map, then asks the main
   * thread to instantiate it in a fresh Worker via spawnChildWorker.
   * Communication between the parent and child is via MessagePort.
   */
  childModules?: Readonly<Record<string, WebAssembly.Module>>;
  /**
   * Optional MemFS snapshot to rehydrate in the child worker before WASI starts.
   * Used by the spawn handler to pass /tmp pipe-file content to child workers so
   * that wash's file-based pipe simulation works across Worker boundaries.
   * Only populated when the parent's /tmp has entries.
   */
  memfsSnapshot?: MemFsSnapshot;
}

export type ToolWorkerMessage =
  | { type: "stdout"; runId: string; chunk: Uint8Array }
  | { type: "stderr"; runId: string; chunk: Uint8Array }
  | {
      type: "done";
      runId: string;
      exitCode: number;
      /**
       * Diff of MemFS writes the child made during its invocation.
       * Only the entries the child modified are included. The parent merges
       * this back into its own MemFS root after the child exits so that
       * subsequent spawns (e.g. the consumer in a pipe) see the written files.
       */
      memfsDiff?: MemFsSnapshot;
    }
  | { type: "crashed"; runId: string; error: string };

export interface ToolRunResult {
  stdout: Uint8Array;
  stderr: Uint8Array;
  exitCode: number | null;
  killed?: "timeout" | "aborted";
}
