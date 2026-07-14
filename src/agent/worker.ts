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
// streams chunks back via Tauri Channel. CSP is now connect-src 'self'
// (same-origin allowed; external origins still blocked by policy).
import { llmFetch, setLlmActiveProvider } from "./llm-fetch";
// Capture the WebView's native fetch BEFORE the llm-fetch polyfill overwrites
// globalThis.fetch. BashToolEnv's compileStreaming loader uses this to fetch
// same-origin WASM static assets (/wasm/<name>); routing those through the LLM
// proxy polyfill would fail the URL allowlist.
const nativeFetch = (globalThis as { fetch: typeof fetch }).fetch.bind(globalThis);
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
import { mobileDefaultsFactory } from "../extensions-default/mobile-defaults";
import { undoRedoFactory } from "../extensions-default/undo-redo";
import { todoFactory } from "../extensions-default/todo";
import { webFetchFactory } from "../extensions-default/web-fetch";
import { sessionShareFactory } from "../extensions-default/session-share";
import { sampleChecklistFactory } from "../extensions-default/sample-checklist";
import { sampleProgressFactory } from "../extensions-default/sample-progress";
import { sampleFormFactory } from "../extensions-default/sample-form";
import { sampleFormattingFactory } from "../extensions-default/sample-formatting";
import { sampleSlotWidgetFactory } from "../extensions-default/sample-slot-widget";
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
import type { CompactionRegistration } from "./session-compactor";
import { gateToolDef } from "./gate-tool-def";
import { ExecutionEnvAdapter, VIRTUAL_CWD } from "./execution-env-adapter";
import { BashToolEnv } from "./bash-tool-env";
import { createJavascriptToolDefinition } from "./js-tool";
import { JsEngineManager } from "./js-engine/manager";
import { createFsHostApi } from "./js-engine/host-api";
import { registerModuleAccessor, registerSpawnChildWorker, registerInvokeFn } from "./wasi-ext-syscalls-impl";
import { spawnChildWorker, spawnJsEngineWorker, terminateJsEngineWorker } from "./worker-tauri-proxy";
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
} from "../stubs/opfs-paths";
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

  const t0MountSnapshot = t();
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
  const mountSnapshotMs = t() - t0MountSnapshot;

  // Start authStorage immediately — it uses Tauri IPC to Stronghold (native
  // key store), has no OPFS dependency, and is the largest single boot phase.
  // Awaited below, just before createAgentSessionRuntime needs it.
  const t0AuthStorage = t();
  const authStoragePromise = createStrongholdAuthStorage({
    onPersistError: (err) => {
      console.error("[worker] Stronghold persist failed:", err);
      if (server) notifyCredentialPersistFailed(server, err);
    },
  });

  // Step 3: Opt-in to persistent OPFS storage so sessions survive eviction under
  // storage pressure. Best-effort — non-blocking. Guard the API existence check
  // so environments that don't implement navigator.storage.persist (e.g.
  // Playwright's worker context) don't produce a TypeError warning.
  const t0Persist = t();
  if (typeof navigator.storage?.persist === "function") {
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
  const t0Approvals = t();
  await primeSyncHandle(pathParts(PATH_APPROVALS_JSON));
  try {
    await writeSystemApprovals(PATH_APPROVALS_JSON, [
      { name: "permission-gate", source: permissionGateSource },
    ]);
  } catch (e) {
    console.warn("[worker] writeSystemApprovals failed (non-fatal):", e);
  }
  const approvalsMs = t() - t0Approvals;

  // Step 4b: Cache the bundled models.json (inlined via Vite `?raw`) into OPFS
  // so ModelRegistry.create() can read it synchronously via the OPFS-backed
  // node:fs stub. Prime the sync handle first so the write finds a pooled
  // handle in place. No Tauri invoke — workers don't get __TAURI_INTERNALS__.
  const t0ModelsJson = t();
  const MODELS_JSON_PATH = PATH_MODELS_JSON;
  await primeSyncHandle(pathParts(PATH_MODELS_JSON));
  writeFileSync(MODELS_JSON_PATH, modelsJsonContent);
  const modelsJsonMs = t() - t0ModelsJson;

  // Phase 3b: Instantiate BashToolEnv and ToolPool. BashToolEnv runs only the
  // synchronous JSPI probe at construction; WASM modules are compiled lazily on
  // the first bash command (see ensureInitialized()). The loader streams each
  // module as a same-origin static asset (/wasm/<name>) through compileStreaming
  // to overlap fetch with compilation. (V8's persistent code cache does NOT
  // survive Android process restart here — see the BashToolEnv header comment.)
  const bashToolEnv = new BashToolEnv(
    ["wash.wasm", "coreutils.wasm", "findutils.wasm", "diffutils.wasm", "ripgrep.wasm"],
    (name) => WebAssembly.compileStreaming(nativeFetch(`/wasm/${name}`)),
  );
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

  // javascript tool (Phase 1): one JsEngineManager for the worker, backed by
  // the same fs_bridge Tauri commands (and Rust-side enforce_approval gating)
  // as the coding tools above. spawnJsEngineWorker/terminateJsEngineWorker are
  // the nested-worker-ban workaround (Android WebView 148) — same shape as
  // ToolPool's spawnToolWorker, plus a real hard-kill for the watchdog.
  const jsEngineManager = new JsEngineManager({
    spawn: async () => {
      const { port, workerId } = await spawnJsEngineWorker();
      port.start();
      return {
        postMessage: (m) => port.postMessage(m),
        get onmessage() {
          return port.onmessage as ((ev: { data: unknown }) => void) | null;
        },
        set onmessage(handler) {
          port.onmessage = handler as (ev: MessageEvent) => void;
        },
        terminate: () => terminateJsEngineWorker(workerId),
      };
    },
    host: createFsHostApi(invoke),
  });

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
    createJavascriptToolDefinition(VIRTUAL_CWD, { manager: jsEngineManager }),
  ];

  const gatedToolDefs: ToolDefinition<any, any>[] = rawToolDefs.map((tool) =>
    gateToolDef(tool, { ui, sessionAllowed }),
  );

  // Await authStorage now — all preceding OPFS phases ran concurrently with it.
  const authStorage = await authStoragePromise;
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


  // Mutable deps object threaded into wrapPiForExtension via OPFSResourceLoader.
  // getHistory is updated after the runtime is created (runtime is not available
  // at resource-loader construction time). Extensions call pi.ui.history() lazily
  // (at renderer run time), so the deferred assignment is safe.
  // registerCompactableType is called eagerly at factory init time (before the
  // runtime exists); registrations are harvested into compactionRegistrations and
  // forwarded to createPiRpcServer so boot-time compaction can use them.
  const compactionRegistrations: CompactionRegistration[] = [];
  const extDeps = {
    getHistory: (): unknown[] => [],
    registerCompactableType: (customType: string, keyFn: (details: unknown) => string): void => {
      compactionRegistrations.push({ customType, keyFn });
    },
  };

  // Create the resource loader once and prime extension bundles before the
  // runtime is created, so getExtensions() returns real results when
  // createAgentSessionRuntime calls it on first session creation.
  //
  // Built-in extensions are registered as TypeScript factories directly so they
  // can import from the worker module graph (e.g. ChecklistWidget) rather than
  // relying on pi.ui injection. User-installed extensions continue to use the
  // OPFS CJS bundle path.
  const t0ResourceLoader = t();
  const resourceLoader = new OPFSResourceLoader(undefined, extDeps, [
    { name: "mobile-defaults", factory: mobileDefaultsFactory as never },
    { name: "undo-redo", factory: undoRedoFactory as never },
    { name: "todo", factory: todoFactory as never },
    { name: "web-fetch", factory: webFetchFactory as never },
    { name: "session-share", factory: sessionShareFactory as never },
    { name: "sample-checklist", factory: sampleChecklistFactory as never },
    { name: "sample-progress", factory: sampleProgressFactory as never },
    { name: "sample-form", factory: sampleFormFactory as never },
    { name: "sample-formatting", factory: sampleFormattingFactory as never },
    { name: "sample-slot-widget", factory: sampleSlotWidgetFactory as never },
  ]);
  const { errors: extErrors } = await resourceLoader.loadExtensionsAsync(VIRTUAL_CWD);
  if (extErrors.length > 0) {
    console.error("[pidroid] extension load errors:", JSON.stringify(extErrors));
  }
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

  // Wire the session-history accessor now that the runtime is available.
  // pi.ui.history() is called lazily by message renderers, so this late
  // binding is safe — no renderer runs before the server is ready.
  extDeps.getHistory = () =>
    (runtime.session.sessionManager as unknown as { buildSessionContext?: () => { messages: unknown[] } })
      .buildSessionContext?.().messages ?? [];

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
    compactionRegistrations,
  });
  const rpcServerMs = t() - t0RpcServer;

  // Emit a second bash_capabilities once lazy init completes (on the first bash
  // command), carrying the full per-module loaded/failed lists. The boot-time
  // event below carries only the degraded flag with empty lists. The handler is
  // registered here (after the server exists) and before any bash command can
  // arrive, so it is always set before it fires.
  bashToolEnv.setReadyHandler((caps) => {
    server!.emit({ type: "bash_capabilities", ...caps });
  });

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
    ...bashToolEnv.getCapabilities(),
  });

  // Emit the boot phase breakdown so the perf baseline script (and any test
  // that calls getPerfTimings()) can see exactly where time was spent.
  // Emitted before the OPFS prune sweep so it arrives before worker_ready.
  server.emit({
    type: "worker_boot_breakdown",
    mountSnapshotMs,
    persistMs,
    opfsInitMs,
    approvalsMs,
    modelsJsonMs,
    authStorageMs,
    settingsMs,
    resourceLoaderMs,
    sessionManagerMs,
    runtimeMs,
    rpcServerMs,
    totalMs,
  });

  if (import.meta.env.PIDROID_TEST_SEAM !== "1") {
    console.log(
      `[pidroid] worker boot breakdown: total=${totalMs.toFixed(0)}ms` +
      ` mountSnapshot=${mountSnapshotMs.toFixed(0)}` +
      ` persist=${persistMs.toFixed(0)} opfsInit=${opfsInitMs.toFixed(0)}` +
      ` approvals=${approvalsMs.toFixed(0)} modelsJson=${modelsJsonMs.toFixed(0)}` +
      ` authStorage=${authStorageMs.toFixed(0)} settings=${settingsMs.toFixed(0)}` +
      ` resourceLoader=${resourceLoaderMs.toFixed(0)} sessionManager=${sessionManagerMs.toFixed(0)}` +
      ` runtime=${runtimeMs.toFixed(0)} rpcServer=${rpcServerMs.toFixed(0)}`,
    );
  }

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
  // NOTE: this log is NOT gated behind PIDROID_TEST_SEAM because Android emulator
  // tests detect worker boot by searching for this exact string in logcat. Suppressing
  // it in test builds (which use PIDROID_TEST_SEAM=1) caused all Android boot waits to
  // time out. The Playwright E2E fixture filters console output independently.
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
