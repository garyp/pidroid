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
import todoWriteSource from "../extensions-default/todo-write.ts?raw";
import webFetchSource from "../extensions-default/web-fetch.ts?raw";
import webSearchSource from "../extensions-default/web-search.ts?raw";
import sessionShareSource from "../extensions-default/session-share.ts?raw";
import { getModel } from "@earendil-works/pi-ai";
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
import { initOPFSStub, primeSyncHandle, writeFileSync } from "../stubs/node-fs";
import { writeSystemApprovals } from "./system-approvals";
import { getOpfsSessionDirHandle } from "./opfs-fs-root";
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

async function init(): Promise<void> {
  const bootStart = t();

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
  await primeSyncHandle(["extensions", ".approvals.json"]);
  try {
    await writeSystemApprovals("", [
      { name: "permission-gate", source: permissionGateSource },
      { name: "mobile-defaults", source: mobileDefaultsSource },
      { name: "undo-redo", source: undoRedoSource },
      { name: "todo-write", source: todoWriteSource },
      { name: "web-fetch", source: webFetchSource },
      { name: "web-search", source: webSearchSource },
      { name: "session-share", source: sessionShareSource },
    ]);
  } catch (e) {
    console.warn("[worker] writeSystemApprovals failed (non-fatal):", e);
  }

  // Step 4b: Cache the bundled models.json (inlined via Vite `?raw`) into OPFS
  // so ModelRegistry.create() can read it synchronously via the OPFS-backed
  // node:fs stub. Prime the sync handle first so the write finds a pooled
  // handle in place. No Tauri invoke — workers don't get __TAURI_INTERNALS__.
  const t0ModelsJson = t();
  const MODELS_JSON_PATH = "/models.json";
  await primeSyncHandle(["models.json"]);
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
  await primeSyncHandle(["settings", "global.json"]);
  await primeSyncHandle(["settings", "project.json"]);
  const settingsStorage = new OPFSSettingsStorage();
  const settingsMs = t() - t0Settings;

  // Write the mobile-defaults extension bundle to OPFS so OPFSResourceLoader
  // can pick it up from resources/extensions/*.js on the next loadExtensionsAsync
  // call. The bundle is a self-contained CommonJS module (evaluated via the
  // minimal `new Function("module", "exports", source)` shim in OPFSResourceLoader).
  //
  // NOTE: The ExtensionAPI does not expose setAutoCompaction; the session_start
  // handler is a stub pending upstream API exposure. See mobile-defaults.ts.
  const MOBILE_DEFAULTS_JS_PATH = "/resources/extensions/mobile-defaults.js";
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
  await primeSyncHandle(["resources", "extensions", "mobile-defaults.js"]);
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
  const UNDO_REDO_JS_PATH = "/resources/extensions/undo-redo.js";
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
  await primeSyncHandle(["resources", "extensions", "undo-redo.js"]);
  writeFileSync(UNDO_REDO_JS_PATH, undoRedoJsBundle);

  // Write the todo-write extension bundle to OPFS. Registers the `todo_write`
  // tool: appends a "todo_list" custom message entry and updates the above-editor
  // widget via ctx.ui.setWidget (Phase 9 WidgetSlot). Also registers a plain-text
  // message renderer for "todo_list".
  //
  // API contract (verified against dist/core/extensions/types.d.ts):
  //   - pi.registerTool({name, label, description, parameters, execute(toolCallId, params, signal, onUpdate, ctx)})
  //   - execute returns: { content: [{type:"text", text}], details: null }
  //   - pi.appendEntry(customType, data?)
  //   - pi.registerMessageRenderer(type, fn)
  //   - ctx.ui.setWidget(key, lines, opts)  ← on ExtensionUIContext, NOT on pi
  const TODO_WRITE_JS_PATH = "/resources/extensions/todo-write.js";
  const todoWriteJsBundle = [
    "// todo-write — todo_write tool + live checklist widget.",
    "// setWidget is on ctx.ui (ExtensionUIContext), not on pi (ExtensionAPI).",
    "module.exports = function todoWriteFactory(pi) {",
    "  pi.registerTool({",
    "    name: \"todo_write\",",
    "    label: \"Write To-Do List\",",
    "    description: \"Write or update the to-do list for the current task\",",
    "    parameters: {",
    "      type: \"object\",",
    "      properties: {",
    "        items: {",
    "          type: \"array\",",
    "          items: {",
    "            type: \"object\",",
    "            properties: {",
    "              text: { type: \"string\" },",
    "              done: { type: \"boolean\" },",
    "            },",
    "            required: [\"text\"],",
    "          },",
    "        },",
    "      },",
    "      required: [\"items\"],",
    "    },",
    "    execute: async function(_toolCallId, params, _signal, _onUpdate, ctx) {",
    "      var items = params.items;",
    "      pi.appendEntry(\"todo_list\", { items: items });",
    "      var lines = items.map(function(it) {",
    "        return (it.done ? \"\\u2611\" : \"\\u2610\") + \" \" + it.text;",
    "      });",
    "      ctx.ui.setWidget(\"todo\", lines, { placement: \"above\" });",
    "      var doneCount = items.filter(function(it) { return it.done; }).length;",
    "      var text = \"Updated to-do list: \" + items.length + \" items (\" + doneCount + \" done).\";",
    "      return { content: [{ type: \"text\", text: text }], details: null };",
    "    },",
    "  });",
    "  pi.registerMessageRenderer(\"todo_list\", function(entry) {",
    "    var items = entry.data.items;",
    "    var lines = items.map(function(it) {",
    "      return (it.done ? \"[x]\" : \"[ ]\") + \" \" + it.text;",
    "    });",
    "    return \"**To-do list**\\n\" + lines.join(\"\\n\");",
    "  });",
    "};",
  ].join("\n");
  await primeSyncHandle(["resources", "extensions", "todo-write.js"]);
  writeFileSync(TODO_WRITE_JS_PATH, todoWriteJsBundle);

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
  const WEB_FETCH_JS_PATH = "/resources/extensions/web-fetch.js";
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
  await primeSyncHandle(["resources", "extensions", "web-fetch.js"]);
  writeFileSync(WEB_FETCH_JS_PATH, webFetchJsBundle);

  // Write the web-search extension bundle to OPFS. Registers the `web_search` tool
  // with multi-provider support (Exa, Tavily, Brave). API key is passed as a tool
  // parameter (Option 4 — no getCredential API on ExtensionAPI in Phase 10).
  //
  // API contract (verified against dist/core/extensions/types.d.ts):
  //   - pi.registerTool({name, label, description, parameters, execute(toolCallId, params, signal, onUpdate, ctx)})
  //   - execute returns: { content: [{type:"text", text}], details: null }
  //   - pi.exec(command, args, opts?) → { stdout, stderr, code, killed }
  //   - No shell injection: command and args are separate argv elements
  const WEB_SEARCH_JS_PATH = "/resources/extensions/web-search.js";
  const webSearchJsBundle = [
    "// web-search — web_search tool with multi-provider support (Exa/Tavily/Brave).",
    "// pi.exec(command, args) — separate argv, no shell injection.",
    "// apiKey passed as tool parameter (Option 4 — no getCredential API in Phase 10).",
    "module.exports = function webSearchFactory(pi) {",
    "  function buildCurlArgs(provider, query, apiKey) {",
    "    if (provider === \"exa\") {",
    "      var body = JSON.stringify({ query: query, numResults: 5, contents: { text: { maxCharacters: 500 } } });",
    "      return [\"curl\", [\"-s\", \"-X\", \"POST\", \"-H\", \"Content-Type: application/json\", \"-H\", \"x-api-key: \" + apiKey, \"-d\", body, \"https://api.exa.ai/search\"]];",
    "    }",
    "    if (provider === \"tavily\") {",
    "      var body = JSON.stringify({ api_key: apiKey, query: query, search_depth: \"basic\", max_results: 5 });",
    "      return [\"curl\", [\"-s\", \"-X\", \"POST\", \"-H\", \"Content-Type: application/json\", \"-d\", body, \"https://api.tavily.com/search\"]];",
    "    }",
    "    // brave",
    "    var url = \"https://api.search.brave.com/res/v1/web/search?q=\" + encodeURIComponent(query) + \"&count=5\";",
    "    return [\"curl\", [\"-s\", \"-H\", \"Accept: application/json\", \"-H\", \"X-Subscription-Token: \" + apiKey, url]];",
    "  }",
    "  function parseResults(provider, raw) {",
    "    try {",
    "      var json = JSON.parse(raw);",
    "      if (provider === \"exa\") {",
    "        return (json.results || []).map(function(r) { return { title: r.title || \"\", url: r.url || \"\", snippet: r.text }; });",
    "      }",
    "      if (provider === \"tavily\") {",
    "        return (json.results || []).map(function(r) { return { title: r.title || \"\", url: r.url || \"\", snippet: r.content }; });",
    "      }",
    "      var web = (json.web && json.web.results) ? json.web.results : [];",
    "      return web.map(function(r) { return { title: r.title || \"\", url: r.url || \"\", snippet: r.description }; });",
    "    } catch(e) { return []; }",
    "  }",
    "  function formatResults(results) {",
    "    if (!results.length) return \"No results found.\";",
    "    return results.map(function(r, i) {",
    "      return (i + 1) + \". **\" + r.title + \"**\\n   \" + r.url + (r.snippet ? \"\\n   \" + r.snippet : \"\");",
    "    }).join(\"\\n\\n\");",
    "  }",
    "  pi.registerTool({",
    "    name: \"web_search\",",
    "    label: \"Web Search\",",
    "    description: \"Search the web (Exa/Tavily/Brave). Pass apiKey parameter with your provider API key.\",",
    "    parameters: {",
    "      type: \"object\",",
    "      properties: {",
    "        query: { type: \"string\", description: \"The search query\" },",
    "        provider: { type: \"string\", enum: [\"exa\", \"tavily\", \"brave\"], description: \"Provider (default: exa)\" },",
    "        apiKey: { type: \"string\", description: \"API key for the chosen provider\" },",
    "      },",
    "      required: [\"query\"],",
    "    },",
    "    execute: async function(_toolCallId, params, _signal, _onUpdate, _ctx) {",
    "      var query = params.query;",
    "      var provider = params.provider || \"exa\";",
    "      var apiKey = params.apiKey;",
    "      if (!apiKey) {",
    "        var envVar = provider === \"exa\" ? \"EXA_API_KEY\" : provider === \"tavily\" ? \"TAVILY_API_KEY\" : \"BRAVE_API_KEY\";",
    "        return { content: [{ type: \"text\", text: \"web_search: apiKey parameter is required. Obtain a \" + provider + \" API key (env \" + envVar + \") and pass it as the apiKey argument.\" }], details: null };",
    "      }",
    "      var pair = buildCurlArgs(provider, query, apiKey);",
    "      var cmd = pair[0]; var args = pair[1];",
    "      var result;",
    "      try {",
    "        result = await pi.exec(cmd, args);",
    "      } catch(err) {",
    "        return { content: [{ type: \"text\", text: \"Error: web_search failed: \" + String(err) }], details: null };",
    "      }",
    "      if (result.code !== 0 && result.stdout.length === 0) {",
    "        return { content: [{ type: \"text\", text: (\"Error: curl exited with code \" + result.code + \". \" + result.stderr).trim() }], details: null };",
    "      }",
    "      var results = parseResults(provider, result.stdout);",
    "      return { content: [{ type: \"text\", text: formatResults(results) }], details: null };",
    "    },",
    "  });",
    "};",
  ].join("\n");
  await primeSyncHandle(["resources", "extensions", "web-search.js"]);
  writeFileSync(WEB_SEARCH_JS_PATH, webSearchJsBundle);

  // Write the session-share extension bundle to OPFS. Registers the `/share` command.
  // Endpoint configured via --share-endpoint CLI flag (pi.registerFlag / pi.getFlag).
  // Session path read from ctx.sessionManager.getSessionFile() (ReadonlySessionManager).
  // cat + curl called with separate argv — no shell injection.
  //
  // API contract (verified against dist/core/extensions/types.d.ts):
  //   - pi.registerFlag("--share-endpoint", { type: "string", default: "" })
  //   - pi.getFlag("share-endpoint") → string | undefined
  //   - pi.registerCommand(name, { handler(args, ctx) })
  //   - pi.exec(command, args) → { stdout, stderr, code, killed }
  //   - ctx.ui.confirm(title, message) → Promise<boolean>
  //   - ctx.ui.notify(message, type?) → void
  //   - ctx.sessionManager.getSessionFile() → string | undefined
  const SESSION_SHARE_JS_PATH = "/resources/extensions/session-share.js";
  const sessionShareJsBundle = [
    "// session-share — /share command that POSTs session JSONL to a configured endpoint.",
    "// Endpoint: --share-endpoint flag (https: only). Session path from ctx.sessionManager.getSessionFile().",
    "// cat + curl called with separate argv — no shell injection.",
    "module.exports = function sessionShareFactory(pi) {",
    "  pi.registerFlag(\"--share-endpoint\", {",
    "    type: \"string\",",
    "    default: \"\",",
    "    description: \"HTTPS URL for the /share command to POST session JSONL to.\",",
    "  });",
    // Register without a leading slash (pi-coding-agent strips "/" before lookup).
    "  pi.registerCommand(\"share\", {",
    "    description: \"Upload the current session JSONL to the configured share endpoint\",",
    "    handler: async function(_args, ctx) {",
    "      var endpoint = pi.getFlag(\"share-endpoint\") || \"\";",
    "      if (!endpoint) {",
    "        ctx.ui.notify(\"No share endpoint set. Run pi with --share-endpoint <URL> to configure it.\", \"warning\");",
    "        return;",
    "      }",
    "      var parsed;",
    "      try { parsed = new URL(endpoint); } catch(e) {",
    "        ctx.ui.notify(\"Invalid share endpoint URL: \" + endpoint, \"warning\");",
    "        return;",
    "      }",
    "      if (parsed.protocol !== \"https:\") {",
    "        ctx.ui.notify(\"Share endpoint must use https: (got \" + parsed.protocol + \"). Set --share-endpoint to an https URL.\", \"warning\");",
    "        return;",
    "      }",
    "      var confirmed = await ctx.ui.confirm(\"Share session\", \"Upload the current session to:\\n\" + endpoint + \"\\n\\nAnyone with the link can read it.\");",
    "      if (!confirmed) return;",
    "      var sessionFile = ctx.sessionManager.getSessionFile();",
    "      if (!sessionFile) {",
    "        ctx.ui.notify(\"No active session file — start a session before sharing.\", \"warning\");",
    "        return;",
    "      }",
    "      ctx.ui.notify(\"Uploading session\\u2026\", \"info\");",
    "      var catResult = await pi.exec(\"cat\", [sessionFile]);",
    "      if (catResult.code !== 0) {",
    "        ctx.ui.notify(\"Failed to read session file: \" + (catResult.stderr || (\"exit code \" + catResult.code)), \"error\");",
    "        return;",
    "      }",
    "      var curlResult = await pi.exec(\"curl\", [\"-s\", \"-w\", \"\\n%{http_code}\", \"-X\", \"POST\", \"-H\", \"Content-Type: application/x-ndjson\", \"-d\", catResult.stdout, endpoint]);",
    "      if (curlResult.code !== 0) {",
    "        ctx.ui.notify((\"Share failed: curl exited with code \" + curlResult.code + \". \" + curlResult.stderr).trim(), \"error\");",
    "        return;",
    "      }",
    "      var lines = curlResult.stdout.trim().split(\"\\n\");",
    "      var httpStatus = parseInt(lines[lines.length - 1] || \"0\", 10);",
    "      if (httpStatus >= 400 || httpStatus === 0) {",
    "        ctx.ui.notify((\"Share failed: server returned HTTP \" + httpStatus + \". \" + curlResult.stderr).trim(), \"error\");",
    "        return;",
    "      }",
    "      ctx.ui.notify(\"Session shared successfully.\", \"info\");",
    "    },",
    "  });",
    "};",
  ].join("\n");
  await primeSyncHandle(["resources", "extensions", "session-share.js"]);
  writeFileSync(SESSION_SHARE_JS_PATH, sessionShareJsBundle);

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
    const services: AgentSessionServices = {
      cwd,
      agentDir,
      authStorage,
      settingsManager: SettingsManager.fromStorage(settingsStorage),
      modelRegistry: ModelRegistry.create(authStorage, MODELS_JSON_PATH),
      resourceLoader,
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

  // Pre-prime the initial session file's OPFS sync handle. The factory's
  // setup callback runs only on new_session/switch_session/fork, so without
  // this step the first append to the boot session's JSONL would throw
  // "OPFS handle not primed" — the sync I/O has nowhere to write.
  const t0SessionManager = t();
  const sessionManager = SessionManager.create(VIRTUAL_CWD);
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
