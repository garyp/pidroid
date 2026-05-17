// IMPORTANT: polyfill fetch BEFORE any imports that call fetch.
// @tauri-apps/plugin-http routes all requests through Rust, bypassing WebView's
// connect-src 'none' CSP while preserving the URL-allowlist security boundary.
import { fetch as tauriHttpFetch } from "@tauri-apps/plugin-http";
(globalThis as any).fetch = tauriHttpFetch;

import { invoke } from "@tauri-apps/api/core";
import { getModel, streamSimple } from "@earendil-works/pi-ai";
import type { StreamFn } from "@earendil-works/pi-agent-core";
import { createCodingTools } from "@earendil-works/pi-coding-agent";
import { createPiRpcServer } from "./pi-rpc-server";
import type { RpcPort } from "./pi-rpc-server";
import { ExecutionEnvAdapter, VIRTUAL_CWD } from "./execution-env-adapter";

const workerSelf = self as unknown as RpcPort;

const adapter = new ExecutionEnvAdapter();

// createCodingTools wires pi-coding-agent's canonical tool set through our
// Tauri-backed Operations adapters. Bash returns a Phase-3-pending error if
// invoked; it becomes functional in Phase 3 when ToolPool + WASM wash lands.
const tools = createCodingTools(VIRTUAL_CWD, {
  read: { operations: adapter.readOps },
  write: { operations: adapter.writeOps },
  edit: { operations: adapter.editOps },
  grep: { operations: adapter.grepOps },
  find: { operations: adapter.findOps },
  ls: { operations: adapter.lsOps },
  bash: { operations: adapter.bashOps },
});

const defaultModel = getModel("anthropic", "claude-haiku-4-5");

async function getApiKey(provider: string): Promise<string | undefined> {
  try {
    const key: string | null = await invoke("auth_get_credential", { provider });
    return key ?? undefined;
  } catch {
    return undefined;
  }
}

const realStreamFn: StreamFn = (model, context, options) =>
  streamSimple(model, context, {
    ...options,
    apiKey: undefined,
  });

createPiRpcServer({
  port: workerSelf,
  streamFn: realStreamFn,
  getApiKey,
  model: defaultModel,
  tools,
});

console.log("[pidroid] agent worker started (real LLM + pi-coding-agent tools)");
