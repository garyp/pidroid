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
