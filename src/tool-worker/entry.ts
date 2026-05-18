// Phase 3b Tool Worker entry — Task 3 ships a minimal version that
// acknowledges Run by immediately posting Done with exitCode=0. Task 4
// replaces the body of the message handler with the real WASI + JSPI loop.

import type { ToolRunRequest, ToolWorkerMessage } from "../agent/tool-pool-protocol";

self.onmessage = async (ev: MessageEvent) => {
  const msg = ev.data as ToolRunRequest;
  if (msg.type !== "run") return;
  // TODO(phase-3b/T4): instantiate browser_wasi_shim WASI, wrap fs imports
  // with WebAssembly.Suspending, build instance from msg.module, call _start.
  (self as unknown as { postMessage(m: ToolWorkerMessage): void }).postMessage({
    type: "done",
    runId: msg.runId,
    exitCode: 0,
  } satisfies ToolWorkerMessage);
};
