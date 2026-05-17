// Polyfill globalThis.fetch BEFORE any imports that may call it.
// Routes through Rust llm_request: validates URL against active provider,
// streams chunks back via Tauri Channel. CSP connect-src 'none' stays.
import { llmFetch } from "./llm-fetch";
(globalThis as any).fetch = llmFetch;

import { invoke } from "@tauri-apps/api/core";
import { getCredential } from "../lib/auth";
import { getModel, streamSimple } from "@earendil-works/pi-ai";
import type { StreamFn } from "@earendil-works/pi-agent-core";
import { createCodingTools } from "@earendil-works/pi-coding-agent";
import { createPiRpcServer } from "./pi-rpc-server";
import type { RpcPort } from "./pi-rpc-server";
import { ExecutionEnvAdapter, VIRTUAL_CWD } from "./execution-env-adapter";

invoke("llm_set_active_provider", { provider: "anthropic" }).catch(() => {});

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
    const key = await getCredential(provider);
    return key ?? undefined;
  } catch (err) {
    console.error("[pidroid] getCredential failed:", err);
    return undefined;
  }
}

const realStreamFn: StreamFn = streamSimple;

createPiRpcServer({
  port: workerSelf,
  streamFn: realStreamFn,
  getApiKey,
  model: defaultModel,
  tools,
});

console.log("[pidroid] agent worker started (real LLM + pi-coding-agent tools)");
