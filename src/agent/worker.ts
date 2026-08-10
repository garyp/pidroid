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
import { llmFetch } from "./llm-fetch";
(globalThis as any).fetch = llmFetch;
// No default `setLlmActiveProvider()` call here: that function only drives
// the legacy Google-OAuth bearer-injection shim in llm-fetch.ts (see its doc
// comment), and the default model is Anthropic, which the shim deliberately
// never injects a bearer for. `setLlmActiveProvider` is invoked later, from
// the `set_model` / `set_active_provider` Pi RPC handlers in
// pi-rpc-server.ts, if/when the user switches to (or signs into) a
// shim-backed provider. The Rust URL-gate (`llm_set_active_provider` Tauri
// command, gating which URL `llm_request` may hit) is a completely separate
// mechanism invoked from App.tsx on the main thread and is unaffected by
// this.

// API shape note (from Phase 4a Step 0 spike):
//
// createAgentSessionRuntime(factory, options) — takes a factory function.
// factory: ({ cwd, agentDir, sessionManager, sessionStartEvent }) => Promise<CreateAgentSessionRuntimeResult>
// The factory closes over fixed inputs and constructs services for the cwd.
//
// createAgentSessionFromServices({ services, sessionManager, model, noTools, customTools, ... })
// services: { cwd, agentDir, modelRuntime, settingsManager, resourceLoader, diagnostics } —
// modelRuntime wraps a CredentialStore internally; there are no separate
// authStorage/modelRegistry fields on AgentSessionServices.
//
// Tools are passed as customTools: ToolDefinition[] with noTools: "builtin".
// createReadToolDefinition / createWriteToolDefinition / createEditToolDefinition / etc.
// from @earendil-works/pi-coding-agent return ToolDefinition<> directly.
//
// ModelRuntime.create({ credentials, modelsPath }) — modelsPath avoids a read_resource Tauri call for models.json.
// SettingsManager.inMemory() — no file I/O.
// SessionManager.create(cwd) — writes JSONL via node:fs alias -> OPFS stub.

import modelsJsonContent from "../../src-tauri/resources/models.json?raw";
import { permissionGateFactory, assertPermissionGateLoaded, PERMISSION_GATE_NAME, type GateConfirm } from "../extensions-default/permission-gate";
import { mobileDefaultsFactory } from "../extensions-default/mobile-defaults";
import { undoRedoFactory } from "../extensions-default/undo-redo";
import { todoFactory } from "../extensions-default/todo";
import { webFetchFactory } from "../extensions-default/web-fetch";
import { cacheMissNoticesFactory } from "../extensions-default/cache-miss-notices";
import { sampleChecklistFactory } from "../extensions-default/sample-checklist";
import { sampleProgressFactory } from "../extensions-default/sample-progress";
import { sampleFormFactory } from "../extensions-default/sample-form";
import { sampleFormattingFactory } from "../extensions-default/sample-formatting";
import { sampleSlotWidgetFactory } from "../extensions-default/sample-slot-widget";
import { testImageToolFactory } from "../extensions-default/test-image-tool";
import { anthropicOAuthProviderFactory } from "../extensions-default/anthropic-oauth-provider";
import { localModelProviderFactory } from "../extensions-default/local-model-provider";
import type { Capability } from "./extension-capabilities";
import { builtinProviders, getBuiltinModel } from "@earendil-works/pi-ai/providers/all";
import {
  createReadToolDefinition,
  createWriteToolDefinition,
  createEditToolDefinition,
  createGrepToolDefinition,
  createFindToolDefinition,
  createLsToolDefinition,
} from "@earendil-works/pi-coding-agent";
import type { ToolDefinition } from "@earendil-works/pi-coding-agent";
import {
  createAgentSessionFromServices,
  createAgentSessionRuntime,
  ModelRegistry,
  ModelRuntime,
  SettingsManager,
  SessionManager,
} from "@earendil-works/pi-coding-agent";
import type {
  CreateAgentSessionRuntimeFactory,
  AgentSessionServices,
} from "@earendil-works/pi-coding-agent";
import { invoke } from "@tauri-apps/api/core";
import { createPiRpcServer, notifyCredentialPersistFailed, withApproval } from "./pi-rpc-server";
import type { PiRpcServer, RpcPort } from "./pi-rpc-server";
import type { CompactionRegistration } from "./session-compactor";
import { ExecutionEnvAdapter, VIRTUAL_CWD } from "./execution-env-adapter";
import { createJavascriptToolDefinition } from "./js-tool";
import { JsEngineManager } from "./js-engine/manager";
import { createFsHostApi } from "./js-engine/host-api";
import { createNetHostApi } from "./js-engine/net-host-api";
import { spawnJsEngineWorker, terminateJsEngineWorker } from "./worker-tauri-proxy";
import { createStrongholdCredentialStore } from "./stronghold-auth-storage";
import { exchangeAnthropicCode, refreshAnthropicToken } from "../oauth/token-http";
import { generatePkcePair } from "../oauth/pkce";
import { drainWriteBuffer, initOPFSStub, primeSyncHandle, writeFileSync } from "../stubs/node-fs";
import { loadMountSnapshot, getMountSnapshot } from "./mount/snapshot";
import { JsDriverRegistry, setJsDriverRegistry } from "./mount/js-driver-registry";
import { OpfsDriver } from "./fs-drivers/opfs";
import { AsyncOpfsDriver } from "./fs-drivers/opfs-async";
import { LayerDispatcher } from "./mount/layer-dispatcher";
import {
  PATH_MODELS_JSON,
  PATH_SETTINGS_GLOBAL,
  PATH_SETTINGS_PROJECT,
  pathParts,
} from "../stubs/opfs-paths";
import { closeAllPooledHandles, getOpfsSessionDirHandle, opfsSessionDirParts } from "./opfs-fs-root";
import { primeSessionHandles } from "./prime-session-handles";
import { OPFSResourceLoader } from "./opfs-resource-loader";
import { OPFSSettingsStorage } from "./opfs-settings-storage";
import { assertNever } from "./worker-test-types";
import type { WorkerTestRequest, WorkerTestResponse } from "./worker-test-types";

// llm_set_active_provider must run on the main thread; worker has no Tauri IPC.
// The main App component invokes it on startup.

const workerSelf = self as unknown as RpcPort;

const defaultModel = getBuiltinModel("anthropic", "claude-haiku-4-5");

// The pi-ai built-in provider id set, computed once and threaded into
// wrapPiForExtension (via extDeps.builtinProviderIds below) so a network-less
// extension's registerProvider call can be rejected outright when it targets
// a built-in id like "anthropic" — see extension-host.ts's registerProvider
// registration-time guard for why overriding a built-in id must be an
// unconditional reject rather than config-shape-dependent.
//
// Deliberately NOT `getBuiltinProviders()` (= `Object.keys(MODELS)` over the
// generated static model catalog): that list omits "radius", a provider
// pi-ai constructs dynamically (no static catalog entry — see
// `BuiltinProvider`'s doc comment in providers/all.d.ts) but which
// `ModelRuntime.create()` still seeds into its builtins map via the
// `builtinProviders()` factory. A guard built on `getBuiltinProviders()`
// alone would silently let a network-less extension register a "radius"
// provider with models baked in — the missing-baseUrl "belt" elsewhere
// doesn't catch that case.
//
// ModelRuntime itself doesn't expose an authoritative "just the builtin
// ids" accessor: `builtins` is a private field, and the public
// `getProviders()` returns the live *composed* set (builtins ∪ configured
// ∪ already-registered extension providers), which would leak extension
// ids into what's supposed to be the builtin allowlist. Instead, derive
// this from the same `builtinProviders()` factory function
// `ModelRuntime.create()` itself calls to seed its builtins map (see
// node_modules/@earendil-works/pi-coding-agent/dist/core/model-runtime.js) —
// that keeps this guard's notion of "built-in" locked to pi-ai's, with no
// hand-maintained id list to drift out of sync again.
const BUILTIN_PROVIDER_IDS = new Set<string>(builtinProviders().map((provider) => provider.id));

// Virtual agent dir — services don't actually read it since we provide them
// all via the services object; this path just satisfies the AgentSessionServices shape.
const VIRTUAL_AGENT_DIR = "/agent";

// ---------------------------------------------------------------------------
// Tool setup
// ---------------------------------------------------------------------------

// Hoisted reference so the `gateConfirm` closure can call requestUI on the
// server once it's created. We assign `server` below after the extensions are
// built. By the time `gateConfirm` is ever invoked (during an agent tool call),
// `server` is non-null.
let server: PiRpcServer | undefined;

// Hoisted reference so the PIDROID_TEST_SEAM message handler below (module
// scope, outside init()) can reach the same ModelRuntime instance the RPC
// server uses. Assigned once init() creates it (see "const modelRuntime ="
// below). Only read by the "registerTestModelProvider" test-seam op.
let testSeamModelRuntime: ModelRuntime | undefined;

// Injected into the permission-gate extension (permissionGateFactory). Presents
// a gated tool call to the user via the custom `gate_tool_call` ApprovalSheet
// (Pi RPC UI request) and maps the decision to the extension's 3-way choice.
// `server!` is read lazily — by the time a tool call fires, the server exists.
const gateConfirm: GateConfirm = async ({ tool, target }) => {
  try {
    const result = await server!.requestUI<{ decision: "allow_once" | "allow_session" | "deny" }>(
      "gate_tool_call",
      { tool, target, description: `Allow ${tool}?` },
    );
    switch (result.decision) {
      case "allow_once": return "once";
      case "allow_session": return "session";
      case "deny": return "deny";
    }
  } catch {
    return "deny";
  }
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

  const t0MountSnapshot = t();
  // Fetch the mount snapshot from Rust and build the JS driver registry.
  // This must happen BEFORE any sync filesystem call (initOPFSStub,
  // primeSyncHandle, writeFileSync, etc.) because the layer-1 dispatcher in
  // src/stubs/node-fs.ts consults the snapshot and routes to the registered
  // driver.  The migration above does NOT need the snapshot (it uses the OPFS
  // DOM API directly).  Everything after this point may rely on the dispatcher.
  await loadMountSnapshot();
  const mountSnapshot = getMountSnapshot();
  const jsMountEntries = mountSnapshot.entries.filter(
    (e) => e.driver_kind === "js" && e.js_driver_id,
  );
  const baseOpfs = jsMountEntries.find((e) => e.js_driver_id === "opfs");
  if (!baseOpfs) {
    throw new Error(
      "mount snapshot missing js:opfs base entry — Rust setup must register /home/user/.pi (id 'opfs')",
    );
  }
  const jsDrivers = new JsDriverRegistry();
  for (const e of jsMountEntries) {
    const sync = new OpfsDriver(e.prefix);
    jsDrivers.registerSync(e.js_driver_id!, sync);
    jsDrivers.registerAsync(e.js_driver_id!, new AsyncOpfsDriver(e.prefix, sync));
  }
  jsDrivers.freeze();
  setJsDriverRegistry(jsDrivers);
  const mountSnapshotMs = t() - t0MountSnapshot;

  // Start the credential store immediately — it uses Tauri IPC to Stronghold
  // (native key store), has no OPFS dependency, and is the largest single boot
  // phase. Awaited below, just before ModelRuntime.create needs it.
  const t0AuthStorage = t();
  const credentialStorePromise = createStrongholdCredentialStore({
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

  // Step 4a: (retired) The OPFS system-approvals ledger boot write used to run
  // here — replaced by the Rust-backed extension pin store (checkPin /
  // recordExtensionPin, wired into the dispatcher/resource loader below).
  // approvalsMs is kept as a boot-breakdown field for continuity; it is now
  // effectively zero since there is no work left in this phase.
  const t0Approvals = t();
  const approvalsMs = t() - t0Approvals;

  // Step 4b: Cache the bundled models.json (inlined via Vite `?raw`) into OPFS
  // so ModelRuntime.create() can read it synchronously via the OPFS-backed
  // node:fs stub. Prime the sync handle first so the write finds a pooled
  // handle in place. No Tauri invoke — workers don't get __TAURI_INTERNALS__.
  const t0ModelsJson = t();
  const MODELS_JSON_PATH = PATH_MODELS_JSON;
  await primeSyncHandle(pathParts(PATH_MODELS_JSON));
  writeFileSync(MODELS_JSON_PATH, modelsJsonContent);
  const modelsJsonMs = t() - t0ModelsJson;

  const ensureApproved = (action: string, target: string, capabilities?: string[]): Promise<void> =>
    withApproval(
      async () => {
        await invoke("approval_enforce", { action, target });
      },
      (method, params) =>
        server!.requestUI<{ token: string; lifetime: "once" | "session" | "project" }>(method, params),
      capabilities,
    );
  const recordExtensionPin = (name: string, hash: string, capabilities: string[]): Promise<void> =>
    invoke("pin_extension", { name, hash, capabilities, approvedAtMs: Date.now() });
  const checkPin = (name: string, hash: string): Promise<{ approved: boolean; capabilities: string[] }> =>
    invoke("check_extension_pin", { name, hash });
  const layer2Dispatcher = new LayerDispatcher(mountSnapshot, jsDrivers, invoke, ensureApproved, recordExtensionPin);
  const adapter = new ExecutionEnvAdapter(layer2Dispatcher);

  // The approval-gated network host (Rust streaming net_fetch commands wrapped
  // in withApproval). Built once and shared by two surfaces: the `javascript`
  // tool's guest `fetch()` (composed into the JsEngineManager host below) and
  // the `web_fetch` extension (injected via `fetchBuffered` at registration
  // further down) — so both route through the same per-origin ApprovalStore
  // gate. `requestUI` reads `server!` lazily
  // because the server is assigned after boot; both callers only invoke it at
  // agent-tool-call time (post-boot), mirroring the `ui.confirm` pattern.
  const netHostApi = createNetHostApi({
    invoke,
    requestUI: (method, params) =>
      server!.requestUI<{ token: string; lifetime: "once" | "session" | "project" }>(method, params),
    withApproval,
  });

  // javascript tool (Phase 1): one JsEngineManager for the worker, backed by
  // the same layer-2 dispatcher (per-mount policy + write-approval gate) as the
  // coding tools above. spawnJsEngineWorker/terminateJsEngineWorker are
  // the nested-worker-ban workaround (Android WebView 148), plus a real
  // hard-kill for the watchdog.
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
    host: {
      // Same layer-2 dispatcher the agent's file tools use, so the js tool has
      // the same per-mount file access as the agent itself.
      ...createFsHostApi(layer2Dispatcher),
      ...netHostApi,
    },
  });

  // Build ToolDefinition[] for all coding tools, wiring Tauri-backed Operations.
  // noTools: "builtin" disables pi's built-in tools; these definitions replace them.
  // write/edit/javascript are gated for approval by the permission-gate default
  // extension's `tool_call` handler (not by wrapping these defs — see below).
  const toolDefs: ToolDefinition<any, any>[] = [
    createReadToolDefinition(VIRTUAL_CWD, { operations: adapter.readOps }),
    createWriteToolDefinition(VIRTUAL_CWD, { operations: adapter.writeOps }),
    createEditToolDefinition(VIRTUAL_CWD, { operations: adapter.editOps }),
    createGrepToolDefinition(VIRTUAL_CWD, { operations: adapter.grepOps }),
    createFindToolDefinition(VIRTUAL_CWD, { operations: adapter.findOps }),
    createLsToolDefinition(VIRTUAL_CWD, { operations: adapter.lsOps }),
    createJavascriptToolDefinition(VIRTUAL_CWD, { manager: jsEngineManager }),
  ];

  // Await the credential store now — all preceding OPFS phases ran
  // concurrently with it — then build the ModelRuntime on top of it.
  const credentialStore = await credentialStorePromise;
  const modelRuntime = await ModelRuntime.create({
    credentials: credentialStore,
    modelsPath: MODELS_JSON_PATH,
  });
  if (import.meta.env.PIDROID_TEST_SEAM === "1") {
    testSeamModelRuntime = modelRuntime;
  }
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
    // Host-mediated buffered fetch, exposed to extensions as `pi.fetch` when
    // the `network` capability is granted (see wrapPiForExtension). Shared
    // with the `javascript` tool's guest fetch() and (until the web-fetch
    // migration) the web_fetch extension's own netFetch dep — same instance,
    // same per-origin ApprovalStore gate.
    netFetch: netHostApi.fetchBuffered,
    builtinProviderIds: BUILTIN_PROVIDER_IDS,
    registerCompactableType: (customType: string, keyFn: (details: unknown) => string): void => {
      // Dedupe by customType (last-write-wins). The factory re-runs
      // loadExtensionsAsync on every session (re)build, so extensions
      // re-register their compactable types each time; without this the array
      // would grow one duplicate per type per /clear/switch/fork for the life
      // of the worker. (Harmless to correctness — createPiRpcServer snapshots
      // this once at boot — but a slow leak, and inconsistent with the
      // renderer-map reset in loadExtensionsAsync.)
      const existing = compactionRegistrations.findIndex((r) => r.customType === customType);
      if (existing >= 0) compactionRegistrations[existing] = { customType, keyFn };
      else compactionRegistrations.push({ customType, keyFn });
    },
  };

  // Create the resource loader once, but re-run loadExtensionsAsync() on every
  // session (re)build inside the factory below — NOT just once here at boot.
  //
  // Why: pi-coding-agent ties each AgentSession to an ExtensionRunner built
  // from resourceLoader.getExtensions(), and AgentSession.dispose() (called on
  // every /clear, session switch, or fork) permanently marks that session's
  // extension runtime "stale" (ExtensionRunner.invalidate() in
  // dist/core/extensions/runner.js). If the SAME cached extensionsResult (and
  // its shared ExtensionRuntime) were handed to every subsequent session, the
  // first replacement in the worker's lifetime would poison it forever: any
  // extension that later calls a pi.* action method (pi.sendMessage,
  // pi.appendEntry, pi.exec, ...) from inside a tool/command/event handler —
  // e.g. todo.ts's emitChecklist() — would throw "This extension ctx is stale
  // after session replacement or reload" on every call from then on, even in
  // a brand-new session. Calling loadExtensionsAsync() again per session
  // rebuild gives each session its own fresh, non-poisoned ExtensionRuntime,
  // matching upstream's own intended pattern (see pi-coding-agent's
  // createAgentSessionServices(), which rebuilds its resourceLoader the same
  // way on every factory invocation).
  //
  // Built-in extensions are registered as TypeScript factories directly so they
  // can import from the worker module graph (e.g. ChecklistWidget) rather than
  // relying on pi.ui injection. User-installed extensions continue to use the
  // OPFS CJS bundle path.
  //
  // Captured in its own const (rather than constructed inline in the array
  // below) so `resetLoadedModel` can be threaded into `createPiRpcServer`
  // further down — see local-model-provider.ts's `resetLoadedModel` doc
  // comment for why the Settings toggle's cross-realm `unload_model` call
  // needs this escape hatch.
  // TODO(default-ext-api): injected `invoke` (raw native-plugin access) and the
  // `control` surface (see below) are host special-treatment a third-party
  // extension can't get — stop-gaps for missing public capabilities. See
  // docs/superpowers/decisions/2026-08-10-default-extensions-no-special-host-treatment.md.
  const localModelProvider = localModelProviderFactory({
    invoke,
    getPreferHardwareModels: () => settingsStorage.getPreferHardwareModels(),
  });
  const resourceLoader = new OPFSResourceLoader(undefined, extDeps, [
    // FIRST so its `tool_call` handler registers before any other extension's
    // tools — `emitToolCall` returns on the first handler that blocks, so the
    // gate must win the veto. Gates write/edit/javascript (GATED_TOOLS) via the
    // injected `gateConfirm`; needs no capabilities (`pi.on` is ungated and it
    // uses no `ctx.ui`).
    // TODO(default-ext-api): injected `gateConfirm` is a stop-gap for a missing
    // public rich-confirmation UI (structured layout + code scroll/collapse that
    // ctx.ui.select can't yet provide). Closest gap to close — see
    // docs/superpowers/decisions/2026-08-10-default-extensions-no-special-host-treatment.md.
    { name: PERMISSION_GATE_NAME, factory: permissionGateFactory({ gateConfirm }) as never, capabilities: [] },
    { name: "mobile-defaults", factory: mobileDefaultsFactory as never, capabilities: [] },
    { name: "undo-redo", factory: undoRedoFactory as never, capabilities: ["ui", "register-command"] },
    { name: "todo", factory: todoFactory as never, capabilities: ["ui", "register-tool", "register-command"] },
    { name: "web-fetch", factory: webFetchFactory() as never, capabilities: ["register-tool", "network"] },
    // cache-miss-notices registers an A2UI message renderer (ui) and listens on
    // message_end (events:current-session, the implicit default); appendEntry +
    // sessionManager reads are current-session and ungated. So: ui only.
    { name: "cache-miss-notices", factory: cacheMissNoticesFactory as never, capabilities: ["ui"] },
    // Registers PiDroid's custom Anthropic OAuth flow (Claude Pro/Max
    // subscription sign-in) via pi-coding-agent's DOCUMENTED
    // `pi.registerProvider()` extension-factory path (see
    // node_modules/@earendil-works/pi-coding-agent/docs/custom-provider.md
    // "Registering Providers" / "OAuth Support"), rather than a direct
    // `ModelRuntime.registerProvider(...)` call from worker init code. Runs
    // during `loadExtensionsAsync` below, which completes well before any
    // login/getAuth call (those are user-triggered post-boot RPC handlers).
    // `models`/`api`/`streamSimple`/`baseUrl`/`apiKey` are deliberately
    // omitted so the built-in Anthropic catalog + Messages-API impl (with
    // its `sk-ant-oat` Bearer sniff) are inherited via
    // `composeModelProvider`'s `base` — see the doc's "Override Existing
    // Provider" section.
    //
    // `capabilities: ["register-provider", "network"]`: `register-provider`
    // is required for any `pi.registerProvider()` call at all
    // (`extension-host.ts`'s `METHOD_CAP`); `network` is required IN
    // ADDITION because this provider's `oauth` config is exactly the
    // network-transport marker `wrapPiForExtension`'s registration-time
    // validator (`assertProviderConfigAllowedWithoutNetwork`) rejects for any
    // extension that lacks `network` — a real OAuth login/refresh round-trip
    // and Bearer-token Anthropic Messages-API traffic both leave the device.
    // Dropping `network` here makes registration throw naming "network" (see
    // `tests/default-extensions-capabilities.test.ts`'s dogfood case for this
    // extension).
    {
      name: "anthropic-oauth",
      // TODO(default-ext-api): injected exchange/refresh/pkce are a stop-gap for
      // missing public OAuth support in the provider/extension API (pi has an
      // `oauth` provider-config path worth investigating). See
      // docs/superpowers/decisions/2026-08-10-default-extensions-no-special-host-treatment.md.
      factory: anthropicOAuthProviderFactory({
        exchange: exchangeAnthropicCode,
        refresh: refreshAnthropicToken,
        pkce: generatePkcePair,
      }) as never,
      capabilities: ["register-provider", "network"],
    },
    // Registers PiDroid's on-device LiteRT-LM models (`pidroid-local`
    // provider) via the same DOCUMENTED `pi.registerProvider()`
    // extension-factory path as anthropic-oauth above, this time using the
    // "Custom Streaming API" (`streamSimple`) rather than `oauth` — see
    // `src/extensions-default/local-model-provider.ts`'s doc comment for the
    // full design writeup (api-string choice, settle-on-reject contract,
    // requestId uniqueness, temperature routing).
    //
    // `capabilities: ["register-provider"]` — NO `network`. `register-provider`
    // is required for `pi.registerProvider()` to be callable at all
    // (`extension-host.ts`'s `METHOD_CAP`), but this extension's data never
    // leaves the device: its entire transport is Tauri `invoke()` calls,
    // `plugin:local-llm|*` / `plugin:file-downloader|*`, through the SAME
    // proxied `@tauri-apps/api/core` `invoke` the worker already imports
    // above (see the top-of-file comment on `worker-tauri-proxy`) — never
    // `pi.fetch`, never pi-ai's own HTTP client. That is now an ENFORCED
    // guarantee, not a self-declared one: `wrapPiForExtension`'s
    // registration-time validator
    // (`assertProviderConfigAllowedWithoutNetwork`) rejects any
    // `pi.registerProvider()` config carrying an HTTP-transport marker
    // (`oauth`/`headers`/`authHeader`/`refreshModels` unconditionally,
    // `baseUrl`/`api`/`apiKey` unless paired with `streamSimple`, and any
    // `models[]` entry's own `baseUrl`/`api` always) UNLESS the extension
    // also holds `network`. This extension's config below sets
    // `baseUrl`/`apiKey`/`api` alongside `streamSimple` purely to satisfy
    // pi-coding-agent's own `validateExtensionProvider` bookkeeping
    // requirements (a placeholder `baseUrl` because `models` is defined, and
    // an `apiKey` to pass its "no authentication method configured" check) —
    // `composeModelProvider` never routes any of this catalog's models
    // through pi-ai's built-in HTTP client, only through `streamSimple`, so
    // the validator exempts them precisely because `streamSimple` is
    // present and no `models[]` entry overrides its own `baseUrl`/`api`. If
    // this extension ever starts using `pi.fetch` or a real per-model
    // `baseUrl`/`api` override, `network` must be added back — the
    // validator (and `tests/default-extensions-capabilities.test.ts`'s
    // dogfood suite) will catch the omission loudly at registration time
    // rather than silently under-granting.
    {
      name: "local-model-provider",
      factory: localModelProvider as never,
      capabilities: ["register-provider"],
    },
    { name: "sample-checklist", factory: sampleChecklistFactory as never, capabilities: ["ui", "register-command"] },
    { name: "sample-progress", factory: sampleProgressFactory as never, capabilities: ["ui", "register-command"] },
    { name: "sample-form", factory: sampleFormFactory as never, capabilities: ["ui", "register-command"] },
    { name: "sample-formatting", factory: sampleFormattingFactory as never, capabilities: ["ui", "register-command"] },
    { name: "sample-slot-widget", factory: sampleSlotWidgetFactory as never, capabilities: ["ui", "register-command"] },
    ...(import.meta.env.PIDROID_TEST_SEAM === "1"
      ? [{ name: "test-image", factory: testImageToolFactory as never, capabilities: ["register-tool"] as Capability[] }]
      : []),
  ], checkPin);
  // Set by the factory's loadExtensionsAsync() call below. Only the FIRST
  // (boot-time) duration feeds worker_boot_breakdown's resourceLoaderMs — later
  // /clear, switch, and fork rebuilds re-run the same load but off the boot path.
  //
  // NOTE: because the load now happens inside the factory (which runs inside
  // createAgentSessionRuntime, timed below as runtimeMs), resourceLoaderMs is a
  // SUBSET of runtimeMs, not a sibling phase. totalMs is measured independently
  // so it stays accurate, but don't sum the individual phase fields expecting a
  // partition — resourceLoaderMs and runtimeMs overlap.
  let resourceLoaderMs = 0;
  let resourceLoaderMsCaptured = false;

  const factory: CreateAgentSessionRuntimeFactory = async ({
    cwd,
    agentDir,
    sessionManager,
    sessionStartEvent,
  }) => {
    // Fresh extension registration for THIS session (initial boot and every
    // later /clear, switch, or fork) — see the comment above resourceLoader.
    const t0ExtLoad = t();
    const { errors: extErrors, runtime: extRuntime } = await resourceLoader.loadExtensionsAsync(cwd);
    if (!resourceLoaderMsCaptured) {
      resourceLoaderMs = t() - t0ExtLoad;
      resourceLoaderMsCaptured = true;
    }
    if (extErrors.length > 0) {
      console.error("[pidroid] extension load errors:", JSON.stringify(extErrors));
    }
    // Fail CLOSED on the security gate: if permission-gate threw during load,
    // refuse to build the session rather than serve write/edit/javascript
    // ungated. (Removing the gate from the built-in list entirely — a code
    // change, not a load failure — would drop the on-device extension-write-gate
    // spec's approval sheet, so that spec covers it.)
    assertPermissionGateLoaded(extErrors);
    // Drain extension-registered custom model providers (built-ins that call
    // `pi.registerProvider()`, e.g. anthropic-oauth-provider.ts,
    // local-model-provider.ts) into `modelRuntime` BEFORE resolving the
    // session's active model below. `pi.registerProvider()` only PUSHES onto
    // `extRuntime.pendingProviderRegistrations` (see
    // node_modules/@earendil-works/pi-coding-agent's extensions/loader.js) —
    // the registration only reaches `modelRuntime` once something drains that
    // queue. Upstream's own `createAgentSessionServices()` does this drain
    // right here (same point in its own boot sequence); PiDroid hand-rolls the
    // rest of that function's job but had been skipping this step, relying
    // instead on AgentSession's LATER internal ExtensionRunner binding (inside
    // `createAgentSessionFromServices` below) to drain it — which happens
    // AFTER `sessionModel` is already resolved and passed in as a hard
    // override. Net effect without this drain: a persisted default
    // provider/model that only an extension registers (`pidroid-local`) is
    // invisible to the `modelRuntime.getModel()` lookup a few lines down on
    // EVERY session (re)creation — initial boot, worker restart, /clear,
    // switch, fork — silently falling back to the hardcoded `defaultModel`
    // instead. Clearing the queue afterward (matching upstream) makes the
    // later ExtensionRunner drain a no-op rather than a harmless duplicate.
    for (const { name, config, extensionPath } of extRuntime.pendingProviderRegistrations) {
      try {
        modelRuntime.registerProvider(name, config);
      } catch (err) {
        const message = err instanceof Error ? err.message : String(err);
        console.error(`[pidroid] extension "${extensionPath}" provider registration error: ${message}`);
      }
    }
    extRuntime.pendingProviderRegistrations = [];
    const sm = SettingsManager.fromStorage(settingsStorage);
    const services: AgentSessionServices = {
      cwd,
      agentDir,
      modelRuntime,
      settingsManager: sm,
      resourceLoader,
      diagnostics: [],
    };
    // Prefer saved default provider/model over the hardcoded fallback.
    // On a fresh install the settings are empty and we fall back to defaultModel.
    const savedProvider = sm.getDefaultProvider();
    const savedModelId = sm.getDefaultModel();
    const sessionModel =
      savedProvider && savedModelId
        ? modelRuntime.getModel(savedProvider, savedModelId)
        : defaultModel;
    const result = await createAgentSessionFromServices({
      services,
      sessionManager,
      sessionStartEvent,
      model: sessionModel,
      noTools: "builtin",
      customTools: toolDefs,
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
  // Prime the OPFS sync handles for every persisted session JSONL file BEFORE
  // continueRecent() runs. continueRecent → findMostRecentSession reads each
  // session file's header synchronously (openSync + readSync via
  // readSessionHeader) to select the most recent session for this cwd. The boot
  // walk no longer pre-opens handles, so an un-primed prior-session file would
  // throw "OPFS handle not primed"; upstream swallows it, drops the session, and
  // continueRecent falls back to create() — a fresh session ID on every restart
  // (the Bug-4 regression). Prime here so the resumed session survives.
  const sessionsDir = `/${opfsSessionDirParts(VIRTUAL_CWD).join("/")}`;
  await primeSessionHandles(sessionsDir);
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
  // The factory above has already run loadExtensionsAsync() at least once (for
  // the initial session), so getExtensions() returns the final result immediately.
  const pendingExtensionErrors = resourceLoader.getExtensions().errors.map((e) => ({
    source: e.path,
    message: e.error,
  }));

  // A shared ModelRegistry backed by the same modelRuntime used by session
  // factories, so the RPC server can serve list_models and list_provider_api_keys
  // without creating a new registry per call. Sessions create their own instance
  // inside the factory closure; this one is for RPC-level queries only.
  const sharedModelRegistry = new ModelRegistry(modelRuntime);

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
    resourceLoader,
    credentialStore,
    modelRuntime,
    modelRegistry: sharedModelRegistry,
    compactionRegistrations,
    settingsStorage,
    // Inject the local-model extension's control surface as one contract-typed
    // object (LocalModelControl) — the RPC server drives it without importing
    // the extension. See src/agent/local-model-control.ts.
    localModelControl: localModelProvider.control,
  });
  const rpcServerMs = t() - t0RpcServer;

  const totalMs = t() - bootStart;

  // Emit buffered extension loader errors so the UI can surface them in
  // DiagnosticsView without requiring the user to inspect OPFS manually.
  for (const err of pendingExtensionErrors) {
    server.emit({ type: "extension_error", ...err });
  }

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
  // Appending build provenance here (not changing the prefix — Android tests
  // match this string with .includes(), never full equality) answers "is this
  // worker actually running the build I think it is" directly from logcat,
  // without needing to open the Diagnostics screen or guess from symptoms.
  console.log(
    `[pidroid] agent worker started (Phase 4a — AgentSessionRuntime + OPFS sessions) ` +
    `[build ${__PIDROID_BUILD_COMMIT_SHORT__}, ${__PIDROID_BUILD_TIME__}` +
    `${__PIDROID_BUILD_DIRTY__ === "1" ? ", dirty" : ""}]`,
  );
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
              // Write through the SAME code path a real extension install
              // takes in production: the agent write tool → LayerDispatcher →
              // AsyncOpfsDriver.writeFile primes the sync handle, then calls
              // OpfsDriver.writeFileSyncRaw. We mirror that exactly here —
              // primeSyncHandle (creates the dir chain + file, pools the handle),
              // then writeFileSync (dispatches to the mount's OpfsDriver, writes
              // the bytes AND updates the in-memory shadow tree).
              //
              // The shadow-tree update is the whole point: existsSync/readdirSync
              // (used by OPFSResourceLoader and elsewhere) answer from the shadow
              // tree, so a file must be recorded there to be visible to a
              // mid-session /reload. A raw navigator.storage write persists to
              // OPFS but bypasses the shadow tree, diverging from production and
              // hiding the install from the resource loader — the Android
              // extension-reload regression this seam previously masked.
              const absPath = "/" + parts.join("/");
              await primeSyncHandle(parts);
              writeFileSync(absPath, content);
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
            case "registerTestModelProvider": {
              const { providerId, modelId, modelName } = msg;
              if (!testSeamModelRuntime) {
                replyError("[worker-test] registerTestModelProvider: modelRuntime not ready yet");
                return;
              }
              // Real ModelRuntime.registerProvider() — the same API surface
              // pi-coding-agent exposes to extensions for dynamic providers.
              // A static `apiKey` is required (registerProvider throws "no
              // authentication method configured" otherwise); it's never used
              // since this test provider is never streamed against.
              testSeamModelRuntime.registerProvider(providerId, {
                name: providerId,
                apiKey: "test-seam-key",
                baseUrl: "https://e2e-test-provider.invalid",
                models: [
                  {
                    id: modelId,
                    name: modelName,
                    api: "anthropic-messages",
                    reasoning: false,
                    input: ["text"],
                    cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
                    contextWindow: 8192,
                    maxTokens: 4096,
                  },
                ],
              });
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
