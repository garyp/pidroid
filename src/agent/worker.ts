// IMPORTANT: polyfill fetch BEFORE any imports that call fetch.
// @tauri-apps/plugin-http routes all requests through Rust, bypassing WebView's
// connect-src 'none' CSP while preserving the URL-allowlist security boundary.
import { fetch as tauriHttpFetch } from "@tauri-apps/plugin-http";
(globalThis as any).fetch = tauriHttpFetch;

import { invoke } from "@tauri-apps/api/core";
import { getModel, streamSimple } from "@earendil-works/pi-ai";
import type { StreamFn } from "@earendil-works/pi-agent-core";
import { createPiRpcServer } from "./pi-rpc-server";
import type { RpcPort } from "./pi-rpc-server";
import { ExecutionEnvAdapter } from "./execution-env-adapter";
import { createTools } from "./tools";

const workerSelf = self as unknown as RpcPort;

const adapter = new ExecutionEnvAdapter();
const tools = createTools(adapter.fileSystem);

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

console.log("[pidroid] agent worker started (real LLM)");
