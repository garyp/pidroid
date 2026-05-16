/**
 * Agent Worker entry point. Runs in a Web Worker context.
 *
 * Constructs the Pi RPC server with the Worker's own message port (the
 * implicit `self`) and the mock streamFn. Phase 2 replaces the mock with
 * real LLM providers routed through Tauri commands.
 */

import { createMockStreamFn } from "./mock-llm";
import { createPiRpcServer } from "./pi-rpc-server";
import type { RpcPort } from "./pi-rpc-server";

// In a Web Worker, `self` has `postMessage` and `onmessage` — same shape as our RpcPort.
const workerSelf = self as unknown as RpcPort;

createPiRpcServer({
  port: workerSelf,
  streamFn: createMockStreamFn(),
});

// Optional log so we can see in DevTools that the worker booted.
console.log("[pidroid] agent worker started");
