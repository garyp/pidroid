// Polyfill globalThis.fetch BEFORE any imports that may call it.
// Routes through Rust llm_request: validates URL against active provider,
// streams chunks back via Tauri Channel. CSP connect-src 'none' stays.
import { llmFetch } from "./llm-fetch";
(globalThis as any).fetch = llmFetch;

import { invoke } from "@tauri-apps/api/core";
import { getCredential } from "../lib/auth";
import { getModel, streamSimple } from "@earendil-works/pi-ai";
import type { AgentTool, StreamFn } from "@earendil-works/pi-agent-core";
import { createCodingTools } from "@earendil-works/pi-coding-agent";
import { createPiRpcServer } from "./pi-rpc-server";
import type { RpcPort } from "./pi-rpc-server";
import { ExecutionEnvAdapter, VIRTUAL_CWD } from "./execution-env-adapter";
import { permissionGate } from "../extensions-default";

invoke("llm_set_active_provider", { provider: "anthropic" }).catch(() => {});

const workerSelf = self as unknown as RpcPort;

const adapter = new ExecutionEnvAdapter();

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

// Track which tool names the user has approved for the entire session.
const sessionAllowed = new Set<string>();

// Hoisted reference so the `ui` closure can call requestUI on the server
// once it's created. We assign `server` below after `gateTools` sets up the
// closure. By the time `confirm` is ever invoked (during an agent tool call),
// `server` is non-null.
let server:
  | { requestUI: <T>(method: any, params: any) => Promise<T>; dispose?: () => void }
  | undefined;

const ui = {
  async confirm(title: string, _options: readonly string[]): Promise<"once" | "session" | "deny"> {
    const [head, ...rest] = title.split("\n");
    const target = rest.join("\n") || "tool call";
    const tool = head.replace(/^Allow\s+/, "").replace(/\?$/, "");
    try {
      const result = await server!.requestUI<{ decision: "allow_once" | "allow_session" | "deny" }>(
        "gate_tool_call",
        { tool, target, description: title },
      );
      switch (result.decision) {
        case "allow_once": return "once";
        case "allow_session": return "session";
        case "deny": return "deny";
      }
    } catch {
      return "deny";
    }
  },
};

function gateTools(tools: AgentTool<any, any>[]): AgentTool<any, any>[] {
  return tools.map((tool) => {
    if (tool.name !== "write" && tool.name !== "edit") return tool;
    const original = tool.execute;
    const wrapped: AgentTool<any, any> = {
      ...tool,
      execute: async (toolCallId, params, signal, onUpdate) => {
        const result = await permissionGate(
          { toolName: tool.name, input: params as Record<string, unknown> },
          { ui, sessionAllowed },
        );
        if (result?.block) {
          return { content: [{ type: "text", text: result.reason }], details: null, isError: true } as any;
        }
        return original(toolCallId, params, signal, onUpdate);
      },
    };
    return wrapped;
  });
}

// createCodingTools wires pi-coding-agent's canonical tool set through our
// Tauri-backed Operations adapters. Bash returns a Phase-3-pending error if
// invoked; it becomes functional in Phase 3 when ToolPool + WASM wash lands.
const tools = gateTools(
  createCodingTools(VIRTUAL_CWD, {
    read: { operations: adapter.readOps },
    write: { operations: adapter.writeOps },
    edit: { operations: adapter.editOps },
    grep: { operations: adapter.grepOps },
    find: { operations: adapter.findOps },
    ls: { operations: adapter.lsOps },
    bash: { operations: adapter.bashOps },
  }),
);

server = createPiRpcServer({
  port: workerSelf,
  streamFn: realStreamFn,
  getApiKey,
  model: defaultModel,
  tools,
});

console.log("[pidroid] agent worker started (real LLM + pi-coding-agent tools)");
