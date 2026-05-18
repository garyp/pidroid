// Polyfill globalThis.fetch BEFORE any imports that may call it.
// Routes through Rust llm_request: validates URL against active provider,
// streams chunks back via Tauri Channel. CSP connect-src 'none' stays.
import { llmFetch } from "./llm-fetch";
(globalThis as any).fetch = llmFetch;

// API shape note (from Phase 4a Step 0 spike):
//
// createAgentSessionRuntime(factory, options) — takes a factory function.
// factory: ({ cwd, agentDir, sessionManager, sessionStartEvent }) => Promise<CreateAgentSessionRuntimeResult>
// The factory closes over fixed inputs and constructs services for the cwd.
//
// createAgentSessionFromServices({ services, sessionManager, model, noTools, customTools, ... })
// services: { cwd, agentDir, authStorage, settingsManager, modelRegistry, resourceLoader, diagnostics }
//
// Tools are passed as customTools: ToolDefinition[] with noTools: "builtin".
// createReadToolDefinition / createWriteToolDefinition / createEditToolDefinition / etc.
// from @earendil-works/pi-coding-agent return ToolDefinition<> directly.
//
// ModelRegistry.inMemory(authStorage) — avoids a read_resource Tauri call for models.json.
// SettingsManager.inMemory() — no file I/O.
// SessionManager.create(cwd) — writes JSONL via node:fs alias -> OPFS stub.

import { invoke } from "@tauri-apps/api/core";
import { getModel } from "@earendil-works/pi-ai";
import type { AgentToolUpdateCallback, AgentToolResult } from "@earendil-works/pi-agent-core";
import {
  createReadToolDefinition,
  createWriteToolDefinition,
  createEditToolDefinition,
  createGrepToolDefinition,
  createFindToolDefinition,
  createLsToolDefinition,
  createBashToolDefinition,
} from "@earendil-works/pi-coding-agent";
import type { ToolDefinition } from "@earendil-works/pi-coding-agent";
import {
  createAgentSessionFromServices,
  createAgentSessionRuntime,
  ModelRegistry,
  SettingsManager,
  SessionManager,
} from "@earendil-works/pi-coding-agent";
import type {
  CreateAgentSessionRuntimeFactory,
  AgentSessionServices,
} from "@earendil-works/pi-coding-agent";
import { createPiRpcServer } from "./pi-rpc-server";
import type { RpcPort } from "./pi-rpc-server";
import { ExecutionEnvAdapter, VIRTUAL_CWD } from "./execution-env-adapter";
import { permissionGate } from "../extensions-default";
import { createStrongholdAuthStorage } from "./stronghold-auth-storage";
import { initOPFSStub, primeSyncHandle } from "../stubs/node-fs";
import { getOpfsSessionDirHandle } from "./opfs-fs-root";
import { NullResourceLoader } from "./null-resource-loader";

invoke("llm_set_active_provider", { provider: "anthropic" }).catch(() => {});

const workerSelf = self as unknown as RpcPort;

const adapter = new ExecutionEnvAdapter();

const defaultModel = getModel("anthropic", "claude-haiku-4-5");

// Virtual agent dir — services don't actually read it since we provide them
// all via the services object; this path just satisfies the AgentSessionServices shape.
const VIRTUAL_AGENT_DIR = "/agent";

// ---------------------------------------------------------------------------
// Tool setup
// ---------------------------------------------------------------------------

// Track which tool names the user has approved for the entire session.
const sessionAllowed = new Set<string>();

// Hoisted reference so the `ui` closure can call requestUI on the server
// once it's created. We assign `server` below after `gatedToolDefs` is built.
// By the time `confirm` is ever invoked (during an agent tool call), `server`
// is non-null.
let server:
  | { requestUI: <T>(method: any, params: any) => Promise<T>; dispose?: () => void }
  | undefined;

const ui = {
  async confirm(title: string, _options: readonly string[]): Promise<"once" | "session" | "deny"> {
    const [head, ...rest] = title.split("\n");
    const target = rest.join("\n") || "tool call";
    const tool = head!.replace(/^Allow\s+/, "").replace(/\?$/, "");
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

// Wrap write/edit ToolDefinitions with the permission gate.
// The gated execute ignores the ExtensionContext parameter (ctx) which is the
// last arg in ToolDefinition.execute — we don't need it for gating.
function gateToolDef<TParams extends object, TDetails>(
  tool: ToolDefinition<any, TDetails>,
): ToolDefinition<any, TDetails> {
  if (tool.name !== "write" && tool.name !== "edit") return tool;
  const original = tool.execute;
  return {
    ...tool,
    execute: async (
      toolCallId: string,
      params: TParams,
      signal: AbortSignal | undefined,
      onUpdate: AgentToolUpdateCallback<TDetails> | undefined,
      ctx: any,
    ): Promise<AgentToolResult<TDetails>> => {
      const result = await permissionGate(
        { toolName: tool.name, input: params as Record<string, unknown> },
        { ui, sessionAllowed },
      );
      if (result?.block) {
        return { content: [{ type: "text", text: result.reason }], details: null as unknown as TDetails, isError: true } as any;
      }
      return original(toolCallId, params, signal, onUpdate, ctx);
    },
  };
}

// Build ToolDefinition[] for all coding tools, wiring Tauri-backed Operations.
// noTools: "builtin" disables pi's built-in tools; these definitions replace them.
const rawToolDefs: ToolDefinition<any, any>[] = [
  createReadToolDefinition(VIRTUAL_CWD, { operations: adapter.readOps }),
  createWriteToolDefinition(VIRTUAL_CWD, { operations: adapter.writeOps }),
  createEditToolDefinition(VIRTUAL_CWD, { operations: adapter.editOps }),
  createGrepToolDefinition(VIRTUAL_CWD, { operations: adapter.grepOps }),
  createFindToolDefinition(VIRTUAL_CWD, { operations: adapter.findOps }),
  createLsToolDefinition(VIRTUAL_CWD, { operations: adapter.lsOps }),
  createBashToolDefinition(VIRTUAL_CWD, { operations: adapter.bashOps }),
];

const gatedToolDefs: ToolDefinition<any, any>[] = rawToolDefs.map(gateToolDef);

// ---------------------------------------------------------------------------
// Async initialization
// ---------------------------------------------------------------------------

async function init(): Promise<void> {
  // Step 3: Opt-in to persistent OPFS storage so sessions survive eviction under
  // storage pressure. Best-effort — non-blocking.
  try {
    const persisted = await navigator.storage.persist();
    if (!persisted) {
      console.warn(
        "[worker] navigator.storage.persist() returned false — OPFS may be evictable under storage pressure",
      );
    }
  } catch (e) {
    console.warn("[worker] navigator.storage.persist() failed:", e);
  }

  // Step 4: Walk the OPFS root and pre-open sync handles for every existing
  // file so SessionManager can use synchronous reads/writes immediately.
  await initOPFSStub();

  // Step 5 / 6: Create AuthStorage backed by Stronghold, then construct the
  // AgentSessionRuntime via the factory pattern.
  //
  // TODO: switch to ModelRegistry.create(authStorage, modelsJsonPath) when
  // Task 10 lands and the worker can resolve + cache the bundled models.json
  // to OPFS via the read_resource Tauri command.
  const authStorage = await createStrongholdAuthStorage({
    onPersistError: (err) => {
      console.error("[worker] Stronghold persist failed:", err);
      // TODO: surface this to the UI via a Pi RPC event in a future task
    },
  });

  const factory: CreateAgentSessionRuntimeFactory = async ({
    cwd,
    agentDir,
    sessionManager,
    sessionStartEvent,
  }) => {
    const services: AgentSessionServices = {
      cwd,
      agentDir,
      authStorage,
      settingsManager: SettingsManager.inMemory(),
      // TODO: switch to ModelRegistry.create(authStorage, modelsJsonPath) when
      // Task 10 adds the read_resource Tauri command and the worker resolves +
      // caches the bundled models.json to OPFS.
      modelRegistry: ModelRegistry.inMemory(authStorage),
      resourceLoader: new NullResourceLoader(),
      diagnostics: [],
    };
    const result = await createAgentSessionFromServices({
      services,
      sessionManager,
      sessionStartEvent,
      model: defaultModel,
      noTools: "builtin",
      customTools: gatedToolDefs,
    });
    return {
      ...result,
      services,
      diagnostics: services.diagnostics,
    };
  };

  const sessionManager = SessionManager.create(VIRTUAL_CWD);
  const runtime = await createAgentSessionRuntime(factory, {
    cwd: VIRTUAL_CWD,
    agentDir: VIRTUAL_AGENT_DIR,
    sessionManager,
  });

  // Step 7: Wire the runtime into the Pi RPC server. The server calls
  // applySessionGuards(runtime.session) on construction and on every rebind,
  // so we do NOT need to call it here.
  server = createPiRpcServer({
    port: workerSelf,
    runtime,
    cwd: VIRTUAL_CWD,
    primeOpfsFile: async (parts) => {
      await primeSyncHandle(parts);
    },
  });

  // Step 8: Best-effort OPFS pruning sweep — remove session JSONL files that
  // are no longer tracked by SessionManager (orphaned by delete_session or a
  // prior crash). Runs after the runtime is live; any concurrently arriving
  // commands are fine since the sweep only removes unknown IDs.
  try {
    const liveSessions = await SessionManager.list(VIRTUAL_CWD);
    const liveFiles = new Set(liveSessions.map((s) => s.path.replace(/^\/+/, "")));

    const sessionsDirHandle = await getOpfsSessionDirHandle(VIRTUAL_CWD);
    for await (const [name, handle] of sessionsDirHandle as unknown as AsyncIterable<[string, FileSystemHandle]>) {
      if (handle.kind !== "file") continue;
      // Session JSONL files are stored directly in the sessions dir.
      // The path relative to OPFS root is what liveFiles holds after stripping leading "/".
      // We reconstruct the relative path from the dir path and file name.
      // The dir path corresponds to /home/user/.pi/agent/sessions/----/
      // so the full OPFS relative path for a file is:
      // "home/user/.pi/agent/sessions/----/<filename>"
      // TODO: verify this path matches what SessionManager.list() returns
      // once the worker can run on a device; the pruning is best-effort.
      const safePath = `--${VIRTUAL_CWD.replace(/^[/\\]/, "").replace(/[/\\:]/g, "-")}--`;
      const relPath = `home/user/.pi/agent/sessions/${safePath}/${name}`;
      if (!liveFiles.has(relPath)) {
        try {
          await sessionsDirHandle.removeEntry(name);
        } catch {
          // Best-effort — ignore remove errors.
        }
      }
    }
  } catch (e) {
    console.warn("[worker] OPFS pruning sweep failed (non-fatal):", e);
  }

  console.log("[pidroid] agent worker started (Phase 4a — AgentSessionRuntime + OPFS sessions)");
}

init().catch((err) => {
  console.error("[pidroid] agent worker initialization failed:", err);
  // Fail fast: the worker is unusable without a runtime. The UI will see no
  // response to commands and should surface an error to the user.
});
