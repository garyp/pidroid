// Install `process` shim BEFORE any imports that may read process.*.
// pi-coding-agent's deps (debug, supports-color) and config.js read
// process.versions.bun / process.platform at module load.
import "../stubs/process-shim";

// Tauri does NOT inject __TAURI_INTERNALS__ into Web Workers on Android
// (Wry only rewrites the main HTML document). The proxy below installs a
// worker-side __TAURI_INTERNALS__ that postMessage's to the main thread,
// where src/lib/worker-tauri-host.ts services the requests via the real
// Tauri API. It must run before any @tauri-apps/api import is evaluated
// (specifically before any invoke() call) — placing it here is enough.
import "./worker-tauri-proxy";

// Polyfill globalThis.fetch BEFORE any imports that may call it.
// Routes through Rust llm_request: validates URL against active provider,
// streams chunks back via Tauri Channel. CSP connect-src 'none' stays.
import { llmFetch, setLlmActiveProvider } from "./llm-fetch";
(globalThis as any).fetch = llmFetch;
// Initialize the OAuth token injector with the default provider so that
// ensureFreshToken() can look up the correct Stronghold key from worker boot.
// App.tsx's llm_set_active_provider call runs on the main thread; this mirrors
// it on the worker side for OAuth token injection only.
setLlmActiveProvider("anthropic");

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

import modelsJsonContent from "../../src-tauri/resources/models.json?raw";
import permissionGateSource from "../extensions-default/permission-gate.ts?raw";
import mobileDefaultsSource from "../extensions-default/mobile-defaults.ts?raw";
import undoRedoSource from "../extensions-default/undo-redo.ts?raw";
import todoSource from "../extensions-default/todo.ts?raw";
import webFetchSource from "../extensions-default/web-fetch.ts?raw";
import sessionShareSource from "../extensions-default/session-share.ts?raw";
import sampleChecklistSource from "../extensions-default/sample-checklist.ts?raw";
import { getModel } from "@earendil-works/pi-ai";
import type { KnownProvider } from "@earendil-works/pi-ai";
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
import { invoke } from "@tauri-apps/api/core";
import { createPiRpcServer, notifyCredentialPersistFailed } from "./pi-rpc-server";
import type { PiRpcServer, RpcPort } from "./pi-rpc-server";
import { gateToolDef } from "./gate-tool-def";
import { ExecutionEnvAdapter, VIRTUAL_CWD } from "./execution-env-adapter";
import { BashToolEnv } from "./bash-tool-env";
import type { AssetServingInvoke } from "./bash-tool-env";
import { registerModuleAccessor, registerSpawnChildWorker, registerInvokeFn } from "./wasi-ext-syscalls-impl";
import { spawnChildWorker } from "./worker-tauri-proxy";
import { ToolPool } from "./tool-pool";
import { createStrongholdAuthStorage } from "./stronghold-auth-storage";
import { drainWriteBuffer, initOPFSStub, primeSyncHandle, writeFileSync } from "../stubs/node-fs";
import { loadMountSnapshot, getMountSnapshot } from "./mount/snapshot";
import { JsDriverRegistry, setJsDriverRegistry } from "./mount/js-driver-registry";
import { OpfsDriver } from "./fs-drivers/opfs";
import { MemFsDriver } from "./fs-drivers/memfs";
import {
  PATH_MODELS_JSON,
  PATH_SETTINGS_GLOBAL,
  PATH_SETTINGS_PROJECT,
  PATH_APPROVALS_JSON,
  extensionBundlePath,
} from "../stubs/opfs-paths";
import { runOpfsMigrationWithLock } from "../stubs/opfs-path-migration";
import { writeSystemApprovals } from "./system-approvals";
import { closeAllPooledHandles, getOpfsSessionDirHandle } from "./opfs-fs-root";
import { OPFSResourceLoader } from "./opfs-resource-loader";
import { OPFSSettingsStorage } from "./opfs-settings-storage";
import { assertNever } from "./worker-test-types";
import type { WorkerTestRequest, WorkerTestResponse } from "./worker-test-types";

// llm_set_active_provider must run on the main thread; worker has no Tauri IPC.
// The main App component invokes it on startup.

const workerSelf = self as unknown as RpcPort;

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
let server: PiRpcServer | undefined;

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

// ---------------------------------------------------------------------------
// Async initialization
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Perf timing helpers — record phase durations for the boot breakdown event.
// All times are performance.now() values (ms since the worker's time origin).
// ---------------------------------------------------------------------------

function t(): number {
  return performance.now();
}

// Convert absolute path "/a/b/c" to ["a", "b", "c"] for primeSyncHandle.
function pathParts(path: string): string[] {
  return path.replace(/^\/+/, "").split("/").filter(Boolean);
}

/**
 * MemFsDriver singleton — placeholder export for future WASI MemFS routing.
 * The driver's `states` map is never populated by the current preopens-based
 * WASI dispatch (WASI MemFS state lives in `fdTable.memfsRoot` in the
 * tool-worker context). Kept as a reference for if/when WASI MemFS is routed
 * through the driver directly rather than via the fd table's memfsRoot.
 */
export let memfsDriverInstance: MemFsDriver | null = null;

async function init(): Promise<void> {
  const bootStart = t();

  // Step 0: Migrate any pre-/home/user/.pi/ OPFS data to the new layout.
  // Must run before any code touches OPFS paths that may have moved. Web
  // Locks serialize against a concurrent service-worker boot.
  await runOpfsMigrationWithLock();

  // Fetch the mount snapshot from Rust and build the JS driver registry.
  // This must happen BEFORE any sync filesystem call (initOPFSStub,
  // primeSyncHandle, writeFileSync, etc.) because the layer-1 dispatcher in
  // src/stubs/node-fs.ts consults the snapshot and routes to the registered
  // driver.  The migration above does NOT need the snapshot (it uses the OPFS
  // DOM API directly).  Everything after this point may rely on the dispatcher.
  await loadMountSnapshot();
  const mountSnapshot = getMountSnapshot();
  const opfsMountEntry = mountSnapshot.entries.find(
    (e) => e.driver_kind === "js" && e.js_driver_id === "opfs",
  );
  if (!opfsMountEntry) {
    throw new Error(
      "mount snapshot missing js:opfs entry — Plan B requires /home/user/.pi mount registered in Rust setup",
    );
  }
  const jsDrivers = new JsDriverRegistry();
  jsDrivers.registerSync("opfs", new OpfsDriver(opfsMountEntry.prefix));
  const memfsDriver = new MemFsDriver();
  memfsDriverInstance = memfsDriver;
  jsDrivers.registerAsync("memfs", memfsDriver);
  jsDrivers.freeze();
  setJsDriverRegistry(jsDrivers);

  // Step 3: Opt-in to persistent OPFS storage so sessions survive eviction under
  // storage pressure. Best-effort — non-blocking.
  const t0Persist = t();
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
  const persistMs = t() - t0Persist;

  // Step 4: Walk the OPFS root and pre-open sync handles for every existing
  // file so SessionManager can use synchronous reads/writes immediately.
  const t0OpfsInit = t();
  await initOPFSStub();
  const opfsInitMs = t() - t0OpfsInit;

  // Step 4a: Pre-prime the OPFS sync handle for the system approvals ledger and
  // write SHA-256 hashes for bundled system extensions so ResourceLoaderAdapter
  // can load them without prompting the user. Best-effort: if the write fails
  // (e.g. Rust write_approvals policy gate not yet approved), log and continue.
  await primeSyncHandle(pathParts(PATH_APPROVALS_JSON));
  try {
    await writeSystemApprovals(PATH_APPROVALS_JSON, [
      { name: "permission-gate", source: permissionGateSource },
      { name: "mobile-defaults", source: mobileDefaultsSource },
      { name: "undo-redo", source: undoRedoSource },
      { name: "todo", source: todoSource },
      { name: "web-fetch", source: webFetchSource },
      { name: "session-share", source: sessionShareSource },
      { name: "sample-checklist", source: sampleChecklistSource },
    ]);
  } catch (e) {
    console.warn("[worker] writeSystemApprovals failed (non-fatal):", e);
  }

  // Step 4b: Cache the bundled models.json (inlined via Vite `?raw`) into OPFS
  // so ModelRegistry.create() can read it synchronously via the OPFS-backed
  // node:fs stub. Prime the sync handle first so the write finds a pooled
  // handle in place. No Tauri invoke — workers don't get __TAURI_INTERNALS__.
  const t0ModelsJson = t();
  const MODELS_JSON_PATH = PATH_MODELS_JSON;
  await primeSyncHandle(pathParts(PATH_MODELS_JSON));
  writeFileSync(MODELS_JSON_PATH, modelsJsonContent);
  const modelsJsonMs = t() - t0ModelsJson;

  // Phase 3b: Instantiate BashToolEnv and ToolPool. BashToolEnv probes JSPI and
  // fetches/compiles WASM modules via Tauri asset_serving. ToolPool manages a
  // fixed pool of tool workers. Both are passed to ExecutionEnvAdapter.
  //
  // Optimization: compile all WASM modules in parallel with Promise.all instead
  // of serially. Saves roughly (N-1) * avg_compile_latency on cold boot.
  const t0BashInit = t();
  const bashToolEnv = new BashToolEnv(invoke as AssetServingInvoke);
  await bashToolEnv.initialize([
    "wash.wasm",
    "coreutils.wasm",
    "findutils.wasm",
    "diffutils.wasm",
    "ripgrep.wasm",
  ]);
  const bashInitMs = t() - t0BashInit;

  // Capture capabilities immediately after initialize() so the per-binary
  // load results are available to emit once the Pi RPC server is ready.
  const bashCapabilities = bashToolEnv.getCapabilities();
  // Register the module accessor so the spawn handler can retrieve compiled
  // modules by name when building the "run" message for the child worker.
  registerModuleAccessor((name) => bashToolEnv.getModule(name));

  // Register the port-based spawn function so wasi_ext_spawn can ask the main
  // thread to instantiate a fresh Worker for each child subprocess. The child
  // runs in isolation — a WASM trap or long-running loop in the child cannot
  // block or crash the parent tool worker.
  registerSpawnChildWorker(spawnChildWorker);

  // Register the Tauri invoke function so spawnViaPort can flush dirty
  // redirect-target work-file fds after a child exits (buffered-redirect fix).
  registerInvokeFn(invoke);

  const toolPool = new ToolPool();
  const adapter = new ExecutionEnvAdapter(bashToolEnv, toolPool);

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

  const gatedToolDefs: ToolDefinition<any, any>[] = rawToolDefs.map((tool) =>
    gateToolDef(tool, { ui, sessionAllowed }),
  );

  // Step 5 / 6: Create AuthStorage backed by Stronghold, then construct the
  // AgentSessionRuntime via the factory pattern.
  const t0AuthStorage = t();
  const authStorage = await createStrongholdAuthStorage({
    onPersistError: (err) => {
      console.error("[worker] Stronghold persist failed:", err);
      if (server) notifyCredentialPersistFailed(server, err);
    },
  });
  const authStorageMs = t() - t0AuthStorage;

  // Prime OPFS sync handles for settings storage files before constructing
  // OPFSSettingsStorage. Settings are global (not per-session), so the same
  // storage instance is shared across all sessions via the factory closure.
  // Both global and project scopes are primed even though the UI only surfaces
  // global — upstream SettingsManager.fromStorage may call withLock("project")
  // internally for default-getter lookups.
  const t0Settings = t();
  await primeSyncHandle(pathParts(PATH_SETTINGS_GLOBAL));
  await primeSyncHandle(pathParts(PATH_SETTINGS_PROJECT));
  const settingsStorage = new OPFSSettingsStorage();
  const settingsMs = t() - t0Settings;

  // Write the mobile-defaults extension bundle to OPFS so OPFSResourceLoader
  // can pick it up from resources/extensions/*.js on the next loadExtensionsAsync
  // call. The bundle is a self-contained CommonJS module (evaluated via the
  // minimal `new Function("module", "exports", source)` shim in OPFSResourceLoader).
  //
  // NOTE: The ExtensionAPI does not expose setAutoCompaction; the session_start
  // handler is a stub pending upstream API exposure. See mobile-defaults.ts.
  const MOBILE_DEFAULTS_JS_PATH = extensionBundlePath("mobile-defaults");
  const mobileDefaultsJsBundle = [
    "// mobile-defaults — sensible defaults for mobile use.",
    "// TODO: Enable auto-compaction when ExtensionAPI exposes setAutoCompaction.",
    "// setAutoCompactionEnabled lives on AgentSession, not ExtensionAPI.",
    "module.exports = function mobileDefaultsFactory(pi) {",
    "  pi.on(\"session_start\", function(_event, _ctx) {",
    "    console.log(\"[mobile-defaults] session_start (auto-compaction stub — upstream API gap)\");",
    "  });",
    "};",
  ].join("\n");
  await primeSyncHandle(pathParts(extensionBundlePath("mobile-defaults")));
  writeFileSync(MOBILE_DEFAULTS_JS_PATH, mobileDefaultsJsBundle);

  // Write the undo-redo extension bundle to OPFS so OPFSResourceLoader can pick
  // it up. Registers /undo and /redo slash commands. Sessions are append-only JSONL;
  // these commands record checkpoint marker entries (not true rollback).
  //
  // API contract (verified against types.d.ts):
  //   - pi.registerCommand(name, { handler(args, ctx) })
  //   - pi.appendEntry(customType, data?)
  //   - ctx.ui.confirm(title, message) → Promise<boolean>
  //   - ctx.ui.notify(message, type?) → void
  //   - ctx.sessionManager.getEntries() → SessionEntry[]
  const UNDO_REDO_JS_PATH = extensionBundlePath("undo-redo");
  const undoRedoJsBundle = [
    "// undo-redo — /undo and /redo checkpoint commands.",
    "// Sessions are append-only JSONL; these commands record checkpoint markers.",
    "// TODO: True branch-based undo (via fork()) is a future enhancement.",
    "module.exports = function undoRedoFactory(pi) {",
    // Register without a leading slash: pi-coding-agent's _tryExecuteExtensionCommand
    // does text.slice(1) to strip the leading "/" from the user's input before
    // calling getCommand(). Extensions must register bare names; pi-rpc-server's
    // get_commands handler adds the "/" prefix back for the UI dropdown.
    "  pi.registerCommand(\"undo\", {",
    "    description: \"Record an undo checkpoint for the most recent agent turn\",",
    "    handler: async function(_args, ctx) {",
    "      var confirmed = await ctx.ui.confirm(",
    "        \"Undo last turn\",",
    "        \"This records an undo checkpoint marker in the session. The history is preserved — pi sessions are append-only.\",",
    "      );",
    "      if (!confirmed) return;",
    "      pi.appendEntry(\"undo_checkpoint\", { action: \"undo\", timestamp: Date.now() });",
    "    },",
    "  });",
    "  pi.registerCommand(\"redo\", {",
    "    description: \"Re-apply the most recently undone turn\",",
    "    handler: async function(_args, ctx) {",
    "      var entries = ctx.sessionManager.getEntries();",
    "      var reversed = entries.slice().reverse();",
    "      var lastUndo = null;",
    "      for (var i = 0; i < reversed.length; i++) {",
    "        var e = reversed[i];",
    "        if (e.type === \"custom\" && e.customType === \"undo_checkpoint\") {",
    "          lastUndo = e;",
    "          break;",
    "        }",
    "      }",
    "      if (!lastUndo) {",
    "        ctx.ui.notify(\"Nothing to redo.\", \"info\");",
    "        return;",
    "      }",
    "      var confirmed = await ctx.ui.confirm(",
    "        \"Redo\",",
    "        \"Reapply the previously undone turn by recording a redo checkpoint marker.\",",
    "      );",
    "      if (!confirmed) return;",
    "      pi.appendEntry(\"redo_checkpoint\", { action: \"redo\", timestamp: Date.now() });",
    "    },",
    "  });",
    "};",
  ].join("\n");
  await primeSyncHandle(pathParts(extensionBundlePath("undo-redo")));
  writeFileSync(UNDO_REDO_JS_PATH, undoRedoJsBundle);

  // Write the todo extension bundle to OPFS. Registers the `todo` tool using the
  // upstream action+details model (list/add/toggle/clear). State is stored in
  // tool result details so session branches automatically get correct state.
  // Registers session_start and session_tree listeners to reconstruct in-memory
  // state from history. Updates the above-editor widget (WidgetSlot) on every
  // tool call. Registers a /todos command that shows a ctx.ui.notify summary
  // (pi-tui TodoListComponent is terminal-only and cannot be ported to WebView).
  //
  // API contract (verified against dist/core/extensions/types.d.ts):
  //   - pi.registerTool({name, label, description, parameters, execute(toolCallId, params, signal, onUpdate, ctx)})
  //   - execute returns: { content: [{type:"text", text}], details: TodoDetails }
  //   - pi.on("session_start" | "session_tree", async (event, ctx) => ...)
  //   - pi.registerCommand(name, { handler(args, ctx) })
  //   - ctx.sessionManager.getBranch() → SessionEntry[]
  //   - ctx.ui.setWidget(key, lines, opts)  ← on ExtensionUIContext, NOT on pi
  //   - ctx.ui.notify(message, type?) — info toast for /todos command
  const TODO_JS_PATH = extensionBundlePath("todo");
  const todoJsBundle = [
    "// todo — action+details todo tool matching upstream pi-coding-agent/examples/extensions/todo.ts.",
    "// State stored in tool result details; session_start/session_tree reconstruct from history.",
    "// /todos command uses ctx.ui.notify (replaces pi-tui TodoListComponent, terminal-only).",
    "module.exports = function todoFactory(pi) {",
    "  var todos = [];",
    "  var nextId = 1;",
    "  function emitChecklist() {",
    "    var content = todos.length > 0",
    "      ? \"Todos:\\n\" + todos.map(function(t) { return \"[\" + (t.done ? \"x\" : \" \") + \"] #\" + t.id + \": \" + t.text; }).join(\"\\n\")",
    "      : \"Todos: (empty)\";",
    "    pi.sendMessage({",
    "      customType: \"checklist\",",
    "      content: content,",
    "      display: true,",
    "      details: {",
    "        items: todos.map(function(t) { return { id: t.id, text: t.text, done: t.done }; }),",
    "        title: \"Todos\",",
    "      },",
    "    });",
    "  }",
    "  function reconstructState(ctx) {",
    "    todos = [];",
    "    nextId = 1;",
    "    var branch = ctx.sessionManager.getBranch();",
    "    for (var i = 0; i < branch.length; i++) {",
    "      var entry = branch[i];",
    "      if (entry.type !== \"message\") continue;",
    "      var msg = entry.message;",
    "      if (msg.role !== \"toolResult\" || msg.toolName !== \"todo\") continue;",
    "      if (msg.details) {",
    "        todos = msg.details.todos;",
    "        nextId = msg.details.nextId;",
    "      }",
    "    }",
    "  }",
    "  function updateWidget(ctx) {",
    "    if (todos.length === 0) {",
    "      ctx.ui.setWidget(\"todo\", [\"(no todos)\"], { placement: \"aboveEditor\" });",
    "      return;",
    "    }",
    "    var lines = todos.map(function(t) {",
    "      return (t.done ? \"\\u2611\" : \"\\u2610\") + \" #\" + t.id + \": \" + t.text;",
    "    });",
    "    ctx.ui.setWidget(\"todo\", lines, { placement: \"aboveEditor\" });",
    "  }",
    "  pi.on(\"session_start\", async function(_event, ctx) { reconstructState(ctx); });",
    "  pi.on(\"session_tree\", async function(_event, ctx) { reconstructState(ctx); });",
    "  pi.registerTool({",
    "    name: \"todo\",",
    "    label: \"Todo\",",
    "    description: \"Manage a todo list. Actions: list, add (text required), toggle (id required), clear\",",
    "    parameters: {",
    "      type: \"object\",",
    "      properties: {",
    "        action: { type: \"string\", enum: [\"list\", \"add\", \"toggle\", \"clear\"], description: \"Action to perform\" },",
    "        text: { type: \"string\", description: \"Todo text (required for add)\" },",
    "        id: { type: \"number\", description: \"Todo ID (required for toggle)\" },",
    "      },",
    "      required: [\"action\"],",
    "    },",
    "    execute: async function(_toolCallId, params, _signal, _onUpdate, ctx) {",
    "      var action = params.action;",
    "      if (action === \"list\") {",
    "        updateWidget(ctx);",
    "        return {",
    "          content: [{ type: \"text\", text: todos.length ? todos.map(function(t) { return \"[\" + (t.done ? \"x\" : \" \") + \"] #\" + t.id + \": \" + t.text; }).join(\"\\n\") : \"No todos\" }],",
    "          details: { action: \"list\", todos: todos.slice(), nextId: nextId },",
    "        };",
    "      }",
    "      if (action === \"add\") {",
    "        if (!params.text) {",
    "          return { content: [{ type: \"text\", text: \"Error: text required for add\" }], details: { action: \"add\", todos: todos.slice(), nextId: nextId, error: \"text required\" } };",
    "        }",
    "        var newTodo = { id: nextId++, text: params.text, done: false };",
    "        todos.push(newTodo);",
    "        updateWidget(ctx);",
    "        emitChecklist();",
    "        return {",
    "          content: [{ type: \"text\", text: \"Added todo #\" + newTodo.id + \": \" + newTodo.text }],",
    "          details: { action: \"add\", todos: todos.slice(), nextId: nextId },",
    "        };",
    "      }",
    "      if (action === \"toggle\") {",
    "        if (params.id === undefined) {",
    "          return { content: [{ type: \"text\", text: \"Error: id required for toggle\" }], details: { action: \"toggle\", todos: todos.slice(), nextId: nextId, error: \"id required\" } };",
    "        }",
    "        var found = null;",
    "        for (var j = 0; j < todos.length; j++) {",
    "          if (todos[j].id === params.id) { found = todos[j]; break; }",
    "        }",
    "        if (!found) {",
    "          return { content: [{ type: \"text\", text: \"Todo #\" + params.id + \" not found\" }], details: { action: \"toggle\", todos: todos.slice(), nextId: nextId, error: \"#\" + params.id + \" not found\" } };",
    "        }",
    "        found.done = !found.done;",
    "        updateWidget(ctx);",
    "        emitChecklist();",
    "        return {",
    "          content: [{ type: \"text\", text: \"Todo #\" + found.id + \" \" + (found.done ? \"completed\" : \"uncompleted\") }],",
    "          details: { action: \"toggle\", todos: todos.slice(), nextId: nextId },",
    "        };",
    "      }",
    "      if (action === \"clear\") {",
    "        var count = todos.length;",
    "        todos = [];",
    "        nextId = 1;",
    "        updateWidget(ctx);",
    "        emitChecklist();",
    "        return {",
    "          content: [{ type: \"text\", text: \"Cleared \" + count + \" todos\" }],",
    "          details: { action: \"clear\", todos: [], nextId: 1 },",
    "        };",
    "      }",
    "      return { content: [{ type: \"text\", text: \"Unknown action: \" + action }], details: { action: \"list\", todos: todos.slice(), nextId: nextId, error: \"unknown action: \" + action } };",
    "    },",
    "  });",
    "  pi.registerCommand(\"todos\", {",
    "    description: \"Show all todos on the current branch\",",
    "    handler: async function(_args, ctx) {",
    "      if (todos.length === 0) {",
    "        ctx.ui.notify(\"No todos yet. Ask the agent to add some!\", \"info\");",
    "        return;",
    "      }",
    "      var doneCount = todos.filter(function(t) { return t.done; }).length;",
    "      var preview = todos.slice(0, 5).map(function(t) { return (t.done ? \"\\u2611\" : \"\\u2610\") + \" #\" + t.id + \": \" + t.text; });",
    "      var suffix = todos.length > 5 ? \"\\n\\u2026and \" + (todos.length - 5) + \" more\" : \"\";",
    "      ctx.ui.notify(doneCount + \"/\" + todos.length + \" completed\\n\" + preview.join(\"\\n\") + suffix, \"info\");",
    "    },",
    "  });",
    "};",
  ].join("\n");
  await primeSyncHandle(pathParts(extensionBundlePath("todo")));
  writeFileSync(TODO_JS_PATH, todoJsBundle);

  // Write the web-fetch extension bundle to OPFS. Registers the `web_fetch` tool
  // with per-domain confirmation (Allow once / Allow for session / Deny) via
  // ctx.ui.select (3-option; verified in types.d.ts). Executes via pi.exec("curl",
  // [...]) — separate args, no shell injection. Output trimmed to 32 KB.
  //
  // API contract (verified against dist/core/extensions/types.d.ts):
  //   - pi.registerTool({name, label, description, parameters, execute(toolCallId, params, signal, onUpdate, ctx)})
  //   - execute returns: { content: [{type:"text", text}], details: null }
  //   - pi.exec(command, args, opts?) → { stdout, stderr, code, killed }
  //   - ctx.ui.select(title, options) → Promise<string | undefined>
  const WEB_FETCH_JS_PATH = extensionBundlePath("web-fetch");
  const webFetchJsBundle = [
    "// web-fetch — web_fetch tool with per-domain confirmation + session allowlist.",
    "// pi.exec(command, args) — separate argv, no shell injection.",
    "// ctx.ui.select(title, options) — 3-option UX (Allow once / Allow for session / Deny).",
    "var MAX_BYTES = 32 * 1024;",
    "module.exports = function webFetchFactory(pi) {",
    "  var sessionAllowlist = new Set();",
    "  pi.registerTool({",
    "    name: \"web_fetch\",",
    "    label: \"Fetch Web Page\",",
    "    description: \"Fetch the content of a URL. Requires user approval for unfamiliar domains.\",",
    "    parameters: {",
    "      type: \"object\",",
    "      properties: {",
    "        url: { type: \"string\", description: \"The URL to fetch (must be http or https)\" },",
    "      },",
    "      required: [\"url\"],",
    "    },",
    "    execute: async function(_toolCallId, params, _signal, _onUpdate, ctx) {",
    "      var url = params.url;",
    "      var parsed;",
    "      try { parsed = new URL(url); } catch(e) {",
    "        return { content: [{ type: \"text\", text: \"Invalid URL: could not parse the provided URL.\" }], details: null };",
    "      }",
    "      if (parsed.protocol !== \"https:\" && parsed.protocol !== \"http:\") {",
    "        return { content: [{ type: \"text\", text: \"Refused: only http/https URLs are allowed (got \" + parsed.protocol + \").\" }], details: null };",
    "      }",
    "      var domain = parsed.hostname;",
    "      if (!sessionAllowlist.has(domain)) {",
    "        var choice = await ctx.ui.select(",
    "          \"Allow web fetch from \" + domain + \"?\",",
    "          [\"Allow once\", \"Allow for session\", \"Deny\"],",
    "        );",
    "        if (!choice || choice === \"Deny\") {",
    "          return { content: [{ type: \"text\", text: \"Error: User denied web fetch for \" + domain + \".\" }], details: null };",
    "        }",
    "        if (choice === \"Allow for session\") { sessionAllowlist.add(domain); }",
    "      }",
    "      var result;",
    "      try {",
    "        result = await pi.exec(\"curl\", [\"-s\", \"-L\", \"--max-time\", \"15\", url]);",
    "      } catch(err) {",
    "        return { content: [{ type: \"text\", text: \"Error fetching \" + url + \": \" + String(err) }], details: null };",
    "      }",
    "      var stdout = result.stdout;",
    "      if (result.code !== 0 && stdout.length === 0) {",
    "        return { content: [{ type: \"text\", text: (\"Error fetching \" + url + \": curl exited with code \" + result.code + \". \" + result.stderr).trim() }], details: null };",
    "      }",
    "      var text = stdout;",
    "      if (text.length > MAX_BYTES) { text = text.slice(0, MAX_BYTES) + \"\\n\\n[Response trimmed at 32 KB]\"; }",
    "      return { content: [{ type: \"text\", text: text }], details: null };",
    "    },",
    "  });",
    "};",
  ].join("\n");
  await primeSyncHandle(pathParts(extensionBundlePath("web-fetch")));
  writeFileSync(WEB_FETCH_JS_PATH, webFetchJsBundle);

  // Write the session-share extension bundle to OPFS. Registers the `/share` command.
  // Uses the native Android share sheet (Intent.ACTION_SEND) via the `share_text`
  // Tauri command. No endpoint configuration required — the system chooser handles
  // the rest (Gmail, Drive, Telegram, Copy, etc.).
  //
  // The bundle accesses `share_text` via globalThis.__TAURI_INTERNALS__.invoke,
  // which is installed by worker-tauri-proxy.ts and proxied to the main thread.
  //
  // API contract (verified against dist/core/extensions/types.d.ts):
  //   - pi.registerCommand(name, { handler(args, ctx) })
  //   - pi.exec(command, args) → { stdout, stderr, code, killed }
  //   - ctx.ui.notify(message, type?) → void
  //   - ctx.sessionManager.getSessionFile() → string | undefined
  const SESSION_SHARE_JS_PATH = extensionBundlePath("session-share");
  const sessionShareJsBundle = [
    "// session-share — /share command that opens the Android native share sheet.",
    "// Session path from ctx.sessionManager.getSessionFile(). No endpoint config needed.",
    "// share_text Tauri command called via globalThis.__TAURI_INTERNALS__.invoke.",
    "module.exports = function sessionShareFactory(pi) {",
    // Register without a leading slash (pi-coding-agent strips "/" before lookup).
    "  pi.registerCommand(\"share\", {",
    "    description: \"Share the current session via the native share sheet\",",
    "    handler: async function(_args, ctx) {",
    "      var sessionFile = ctx.sessionManager.getSessionFile();",
    "      if (!sessionFile) {",
    "        ctx.ui.notify(\"No active session file \\u2014 start a session before sharing.\", \"error\");",
    "        return;",
    "      }",
    "      ctx.ui.notify(\"Sharing session\\u2026\", \"info\");",
    "      var catResult = await pi.exec(\"cat\", [sessionFile]);",
    "      if (catResult.code !== 0) {",
    "        ctx.ui.notify(\"Failed to read session file: \" + (catResult.stderr || (\"exit code \" + catResult.code)), \"error\");",
    "        return;",
    "      }",
    "      try {",
    "        await globalThis.__TAURI_INTERNALS__.invoke(\"share_text\", { text: catResult.stdout });",
    "      } catch(err) {",
    "        ctx.ui.notify(\"Share failed: \" + (err instanceof Error ? err.message : String(err)), \"error\");",
    "      }",
    "    },",
    "  });",
    "};",
  ].join("\n");
  await primeSyncHandle(pathParts(extensionBundlePath("session-share")));
  writeFileSync(SESSION_SHARE_JS_PATH, sessionShareJsBundle);

  // Write the sample-checklist extension bundle to OPFS. Registers the `/checklist`
  // command. Users run `/checklist milk, eggs, bread` to get a tappable checklist.
  // Demonstrates the interactive custom-entry mechanism: onCustomEntryAction routes
  // toggle actions by subKey, and session_start/session_tree reconstruct state from
  // the last matching custom_entry snapshot for each subKey.
  //
  // API contract (verified against dist/core/extensions/types.d.ts):
  //   - pi.registerCommand(name, { handler(args, ctx) })
  //   - pi.sendMessage({ customType, content, display, details }) — CustomMessageEntry
  //   - pi.on("session_start" | "session_tree", async (event, ctx) => ...)
  //   - pi.onCustomEntryAction(handler) — PiDroid extension point
  //   - ctx.sessionManager.getBranch() → SessionEntry[]
  const SAMPLE_CHECKLIST_JS_PATH = "/resources/extensions/sample-checklist.js";
  const sampleChecklistJsBundle = [
    "// sample-checklist — interactive checklist demo extension.",
    "module.exports = function sampleChecklistFactory(pi) {",
    "  var lists = new Map();",
    "  function emit(subKey) {",
    "    var items = lists.get(subKey);",
    "    if (!items) return;",
    "    var content = \"Checklist '\" + subKey + \"':\\n\" + items.map(function(i) { return \"[\" + (i.done ? \"x\" : \" \") + \"] \" + i.text; }).join(\"\\n\");",
    "    pi.sendMessage({",
    "      customType: \"checklist\",",
    "      content: content,",
    "      display: true,",
    "      details: {",
    "        items: items.map(function(i) { return { id: i.id, text: i.text, done: i.done }; }),",
    "        title: subKey,",
    "        handlerSubKey: subKey,",
    "      },",
    "    });",
    "  }",
    "  function reconstruct(ctx) {",
    "    lists.clear();",
    "    var branch = ctx.sessionManager.getBranch();",
    "    for (var i = 0; i < branch.length; i++) {",
    "      var e = branch[i];",
    "      if (e.type !== \"custom_message\") continue;",
    "      if (e.customType !== \"checklist\") continue;",
    "      if (!e.details || e.details.__pidroidExt !== \"sample-checklist\") continue;",
    "      var subKey = e.details.handlerSubKey;",
    "      if (!subKey || !Array.isArray(e.details.items)) continue;",
    "      lists.set(subKey, e.details.items.map(function(it) { return { id: it.id, text: it.text, done: it.done }; }));",
    "    }",
    "  }",
    "  pi.on(\"session_start\", async function(_e, ctx) { reconstruct(ctx); });",
    "  pi.on(\"session_tree\", async function(_e, ctx) { reconstruct(ctx); });",
    "  pi.onCustomEntryAction(function(event) {",
    "    if (event.action !== \"toggle\") return;",
    "    var items = lists.get(event.subKey);",
    "    if (!items) return;",
    "    var payload = event.payload || {};",
    "    if (payload.itemId === undefined) return;",
    "    var item = null;",
    "    for (var i = 0; i < items.length; i++) { if (items[i].id === payload.itemId) { item = items[i]; break; } }",
    "    if (!item) return;",
    "    item.done = !item.done;",
    "    emit(event.subKey);",
    "  });",
    "  pi.registerCommand(\"checklist\", {",
    "    description: \"Create an interactive checklist from a comma-separated list\",",
    "    handler: async function(args, _ctx) {",
    "      var argString = typeof args === \"string\" ? args : \"\";",
    "      var texts = argString.split(\",\").map(function(s) { return s.trim(); }).filter(function(s) { return s.length > 0; });",
    "      if (texts.length === 0) return;",
    "      var subKey = \"list-\" + Date.now();",
    "      var items = texts.map(function(text, i) { return { id: i + 1, text: text, done: false }; });",
    "      lists.set(subKey, items);",
    "      emit(subKey);",
    "    },",
    "  });",
    "};",
  ].join("\n");
  await primeSyncHandle(["resources", "extensions", "sample-checklist.js"]);
  writeFileSync(SAMPLE_CHECKLIST_JS_PATH, sampleChecklistJsBundle);

  // Create the resource loader once and prime extension bundles before the
  // runtime is created, so getExtensions() returns real results when
  // createAgentSessionRuntime calls it on first session creation.
  const t0ResourceLoader = t();
  const resourceLoader = new OPFSResourceLoader();
  await resourceLoader.loadExtensionsAsync(VIRTUAL_CWD);
  const resourceLoaderMs = t() - t0ResourceLoader;

  const factory: CreateAgentSessionRuntimeFactory = async ({
    cwd,
    agentDir,
    sessionManager,
    sessionStartEvent,
  }) => {
    const sm = SettingsManager.fromStorage(settingsStorage);
    const services: AgentSessionServices = {
      cwd,
      agentDir,
      authStorage,
      settingsManager: sm,
      modelRegistry: ModelRegistry.create(authStorage, MODELS_JSON_PATH),
      resourceLoader,
      diagnostics: [],
    };
    // Prefer saved default provider/model over the hardcoded fallback.
    // On a fresh install the settings are empty and we fall back to defaultModel.
    const savedProvider = sm.getDefaultProvider();
    const savedModelId = sm.getDefaultModel();
    const sessionModel =
      savedProvider && savedModelId
        ? getModel(savedProvider as KnownProvider, savedModelId as never)
        : defaultModel;
    const result = await createAgentSessionFromServices({
      services,
      sessionManager,
      sessionStartEvent,
      model: sessionModel,
      noTools: "builtin",
      customTools: gatedToolDefs,
    });
    return {
      ...result,
      services,
      diagnostics: services.diagnostics,
    };
  };

  // Continue the most recent session (or create a new one on fresh install).
  // This ensures message history survives WebView restarts / app backgrounding.
  //
  // Pre-prime the session file's OPFS sync handle so the very first append
  // (which happens synchronously in the upstream worker-internal code) finds
  // a primed handle and doesn't throw "OPFS handle not primed".
  // We must prime the *resumed* file path, which may differ from a fresh
  // create() path, so we read getSessionFile() after continueRecent() resolves.
  const t0SessionManager = t();
  const sessionManager = SessionManager.continueRecent(VIRTUAL_CWD);
  const initialSessionFile = sessionManager.getSessionFile();
  if (initialSessionFile) {
    const parts = initialSessionFile.replace(/^\/+/, "").split("/").filter(Boolean);
    await primeSyncHandle(parts);
  }
  const sessionManagerMs = t() - t0SessionManager;

  const t0Runtime = t();
  const runtime = await createAgentSessionRuntime(factory, {
    cwd: VIRTUAL_CWD,
    agentDir: VIRTUAL_AGENT_DIR,
    sessionManager,
  });
  const runtimeMs = t() - t0Runtime;

  // Collect extension loader errors before the server is created so we can
  // emit them as extension_error events once the server port is ready.
  // The loader has already run loadExtensionsAsync() above, so getExtensions()
  // returns the final result immediately.
  const pendingExtensionErrors = resourceLoader.getExtensions().errors.map((e) => ({
    source: e.path,
    message: e.error,
  }));

  // A shared ModelRegistry backed by the same authStorage used by session
  // factories, so the RPC server can serve list_models and list_provider_api_keys
  // without creating a new registry per call. Sessions create their own instance
  // inside the factory closure; this one is for RPC-level queries only.
  const sharedModelRegistry = ModelRegistry.create(authStorage, MODELS_JSON_PATH);

  // Step 7: Wire the runtime into the Pi RPC server. The server calls
  // applySessionGuards(runtime.session) on construction and on every rebind,
  // so we do NOT need to call it here.
  const t0RpcServer = t();
  server = createPiRpcServer({
    port: workerSelf,
    runtime,
    cwd: VIRTUAL_CWD,
    primeOpfsFile: async (parts) => {
      await primeSyncHandle(parts);
    },
    toolPool,
    bashToolEnv,
    resourceLoader,
    authStorage,
    modelRegistry: sharedModelRegistry,
  });
  const rpcServerMs = t() - t0RpcServer;

  const totalMs = t() - bootStart;

  // Emit buffered extension loader errors so the UI can surface them in
  // DiagnosticsView without requiring the user to inspect OPFS manually.
  for (const err of pendingExtensionErrors) {
    server.emit({ type: "extension_error", ...err });
  }

  // Emit bash capabilities so the UI can show a degraded-shell hint without
  // waiting for the user to invoke a missing binary (e.g. findutils.wasm not
  // bundled). Emitted after extension errors so the client sees a consistent
  // boot sequence: extension_error* then bash_capabilities.
  server.emit({
    type: "bash_capabilities",
    ...bashCapabilities,
  });

  // Emit the boot phase breakdown so the perf baseline script (and any test
  // that calls getPerfTimings()) can see exactly where time was spent.
  // Emitted before the OPFS prune sweep so it arrives before worker_ready.
  server.emit({
    type: "worker_boot_breakdown",
    persistMs,
    opfsInitMs,
    modelsJsonMs,
    bashInitMs,
    authStorageMs,
    settingsMs,
    resourceLoaderMs,
    sessionManagerMs,
    runtimeMs,
    rpcServerMs,
    totalMs,
  });

  console.log(
    `[pidroid] worker boot breakdown: total=${totalMs.toFixed(0)}ms` +
    ` persist=${persistMs.toFixed(0)} opfsInit=${opfsInitMs.toFixed(0)}` +
    ` modelsJson=${modelsJsonMs.toFixed(0)} bashInit=${bashInitMs.toFixed(0)}` +
    ` authStorage=${authStorageMs.toFixed(0)} settings=${settingsMs.toFixed(0)}` +
    ` resourceLoader=${resourceLoaderMs.toFixed(0)} sessionManager=${sessionManagerMs.toFixed(0)}` +
    ` runtime=${runtimeMs.toFixed(0)} rpcServer=${rpcServerMs.toFixed(0)}`,
  );

  // Step 8: Best-effort OPFS pruning sweep — deferred to avoid blocking worker_ready.
  // Run after the server is wired up so it executes during idle time rather than
  // on the critical boot path. Uses queueMicrotask to yield to the event loop first.
  // TODO: the prune sweep races against UI-initiated list_sessions calls.
  // Worst case: a fast first list_sessions returns a stale entry that is
  // then pruned. No data loss; just a momentary phantom row.
  queueMicrotask(() => {
    void (async () => {
      try {
        const liveSessions = await SessionManager.list(VIRTUAL_CWD);
        // Safety guard: if list() returns empty (e.g. due to a stub or upstream
        // error), skip pruning entirely. Deleting all session files when we cannot
        // confirm which ones are live would cause irreversible data loss and break
        // session resume (Bug-4 regression class).
        if (liveSessions.length === 0) {
          return;
        }
        const liveFiles = new Set(liveSessions.map((s) => s.path.replace(/^\/+/, "")));

        const sessionsDirHandle = await getOpfsSessionDirHandle(VIRTUAL_CWD);
        let pruned = 0;
        let failed = 0;
        const safePath = `--${VIRTUAL_CWD.replace(/^[/\\]/, "").replace(/[/\\:]/g, "-")}--`;
        for await (const [name, handle] of sessionsDirHandle as unknown as AsyncIterable<[string, FileSystemHandle]>) {
          if (handle.kind !== "file") continue;
          const relPath = `home/user/.pi/agent/sessions/${safePath}/${name}`;
          if (!liveFiles.has(relPath)) {
            try {
              await sessionsDirHandle.removeEntry(name);
              pruned++;
            } catch {
              failed++;
            }
          }
        }
        if (pruned > 0 || failed > 0) {
          console.log(`[worker] OPFS pruning sweep: pruned ${pruned} orphaned, ${failed} failed`);
        }
      } catch (e) {
        console.warn("[worker] OPFS pruning sweep failed (non-fatal):", e);
      }
    })();
  });

  // worker_ready is emitted by createPiRpcServer once its onmessage handler
  // is attached — no separate emit needed here.
  console.log("[pidroid] agent worker started (Phase 4a — AgentSessionRuntime + OPFS sessions)");
}

init().catch((err) => {
  const stack = err instanceof Error && err.stack ? err.stack : "(no stack)";
  console.error(
    "[pidroid] agent worker initialization failed: " + String(err) + "\nSTACK:\n" + stack,
  );
  // Do not postMessage here: the worker is about to close and any message
  // posted at this point would not conform to the Pi RPC protocol, causing
  // the client to log an "unknown event" warning. The console.error above
  // surfaces the failure in logcat. The App's worker.onerror handler
  // (worker-tauri-host.ts) will fire independently if the crash propagates.
  (self as unknown as { close(): void }).close();
});

// ---------------------------------------------------------------------------
// Worker-side test-seam message handler (PIDROID_TEST_SEAM only)
//
// Intercepts messages with `__pidroidWorkerTest: true` and handles OPFS
// operations (writeResource, clearResources) directly inside the worker's
// OPFS context.  This guarantees that files written via the test seam are
// visible to the same worker regardless of which WebView origin hosts it
// (main-thread OPFS and service-WebView OPFS are different origins on
// Android; routing writes through the worker collapses both origins into one).
//
// Path policy: `writeResource` accepts any `parts` path under the worker's
// OPFS root.  There is intentionally NO namespace restriction — a test
// passing `parts: ["models.json"]` will overwrite the cached models file.
// This is acceptable because the entire handler is stripped from production
// builds by the `PIDROID_TEST_SEAM` env gate; only test code can reach it.
//
// Wire format (main → worker):
//   { __pidroidWorkerTest: true, seq: number, op: "writeResource", parts: string[], content: string }
//   { __pidroidWorkerTest: true, seq: number, op: "clearResources" }
//
// Wire format (worker → main):
//   { __pidroidWorkerTest: true, seq: number, ok: true }
//   { __pidroidWorkerTest: true, seq: number, ok: false, error: string }
// ---------------------------------------------------------------------------

if (import.meta.env.PIDROID_TEST_SEAM === "1") {
  (self as unknown as { addEventListener: (type: string, listener: (ev: MessageEvent) => void) => void })
    .addEventListener("message", (ev: MessageEvent) => {
      const raw = ev.data as Record<string, unknown> | null | undefined;
      if (!raw || raw.__pidroidWorkerTest !== true) return;

      // Cast to the typed request union after the sentinel check above.
      const msg = raw as WorkerTestRequest;
      const { seq } = msg;

      const reply = (): void => {
        (self as unknown as { postMessage: (msg: unknown) => void }).postMessage(
          { __pidroidWorkerTest: true, seq, ok: true } satisfies WorkerTestResponse,
        );
      };
      const replyError = (error: string): void => {
        (self as unknown as { postMessage: (msg: unknown) => void }).postMessage(
          { __pidroidWorkerTest: true, seq, ok: false, error } satisfies WorkerTestResponse,
        );
      };

      void (async () => {
        try {
          switch (msg.op) {
            case "writeResource": {
              const { parts, content } = msg;
              if (!Array.isArray(parts) || parts.length === 0) {
                replyError("[worker-test] writeResource: parts must be a non-empty array");
                return;
              }
              if (typeof content !== "string") {
                replyError("[worker-test] writeResource: content must be a string");
                return;
              }
              // Write directly using async OPFS DOM API (no sync handle pool needed).
              let dir: FileSystemDirectoryHandle = await navigator.storage.getDirectory();
              for (const part of parts.slice(0, -1)) {
                dir = await dir.getDirectoryHandle(part, { create: true });
              }
              const fileName = parts[parts.length - 1]!;
              const fileHandle = await dir.getFileHandle(fileName, { create: true });
              const writable = await fileHandle.createWritable();
              await writable.write(new TextEncoder().encode(content));
              await writable.close();
              reply();
              break;
            }
            case "clearResources": {
              // Close all open sync handles before deleting — removeEntry throws
              // if a file has an active FileSystemSyncAccessHandle held by this
              // worker.
              closeAllPooledHandles();
              const root = await navigator.storage.getDirectory();
              const names: string[] = [];
              for await (const [name] of root as unknown as AsyncIterable<[string, FileSystemHandle]>) {
                names.push(name);
              }
              for (const name of names) {
                await root.removeEntry(name, { recursive: true });
              }
              reply();
              break;
            }
            case "flushBuffer":
              await drainWriteBuffer();
              reply();
              break;
            default:
              // TypeScript exhaustiveness: if a new op is added to WorkerTestRequest
              // without a case here, the compiler will error on this line.
              assertNever(msg, "worker test-seam handler");
          }
        } catch (err) {
          replyError(err instanceof Error ? err.message : String(err));
        }
      })();
    });
}
