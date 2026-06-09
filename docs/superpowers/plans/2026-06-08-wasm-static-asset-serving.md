# WASM Static Asset Serving Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Serve bash WASM modules as same-origin static assets and compile them via `WebAssembly.compileStreaming`, so V8's persistent code cache lets warm app restarts skip recompilation — and drop the `asset_serving` Rust IPC command + `include_bytes!` embedding (~13 MB APK reduction).

**Architecture:** `BashToolEnv` becomes lazy and self-contained: its constructor runs only the synchronous JSPI probe; the first bash command triggers `ensureInitialized()`, which compiles every allowlisted module in parallel through an injected `ModuleLoader` that streams `/wasm/<name>` (a same-origin static asset) through `compileStreaming`. The Rust IPC byte-serving path is deleted; each WebView fetches its own bundled WASM. CSP `connect-src` widens `'none'` → `'self'` to permit the same-origin fetch. Loading is fail-fast: a module that fails to compile is recorded in `failed`, with no byte-fetch fallback.

**Tech Stack:** TypeScript (strict, `verbatimModuleSyntax`), Vite 6 plugin API, Tauri 2.x (Rust), Kotlin (Android service WebView), vitest (Node env), Playwright, Android emulator (vitest).

**Supersedes:** `docs/superpowers/specs/2026-06-07-wasm-lazy-init-and-caching` (unmerged on branch `worktree-bridge-cse_01Kj7vJLmnB2cEw41duU5Nco`). That design used an IndexedDB module cache, which fails on Android WebView with `DataCloneError` (a `WebAssembly.Module` is not structured-cloneable). This plan keeps that design's lazy-init + two-phase `bash_capabilities` emit, but replaces the IDB cache with the V8 code cache via `compileStreaming`. Spec: `docs/superpowers/specs/2026-06-08-wasm-static-asset-serving-design.md`.

**WASM source location:** Per the spec, the bash WASM binaries move to `public/wasm/`. After Task 3 removes `asset_serving` + the `include_bytes!` embedding, nothing on the Rust/Tauri side reads `src-tauri/resources/wasm/` anymore, so this is a clean relocation (not a copy). Vite serves `public/` at the origin root in dev with the correct `application/wasm` MIME and copies it verbatim into `dist/` at build, so `/wasm/<name>` resolves on the dev server and via `tauri://localhost` with zero custom serving code. The lockfile (`bundle.lock.json`) is the committed reproducibility *input*; it moves to `scripts/wasm/bundle.lock.json` — next to the `fetch-wasm-bundle.mjs` / `build-wasm-utils.sh` scripts that consume it — along with the bundle `README.md`. It must NOT live in `public/`, because Vite copies everything in `public/` into `dist/` and we don't ship the lockfile. The fetch script's output dir and lockfile path, currently coupled, are decoupled into two constants. After the move `src-tauri/resources/wasm/` is empty and removed.

---

## File Structure

**Modified:**
- `src/pi-rpc/types.ts` — remove `bashInitMs` from `worker_boot_breakdown` event.
- `src/types/global.d.ts` — remove `bashInitMs` from the boot-breakdown timings interface.
- `src/App.tsx` — remove `bashInitMs` from the `worker_boot_breakdown` handler.
- `tests/perf/baseline.ts` — remove `bashInitMs` field + its two log lines.
- `src/agent/worker.ts` — capture `nativeFetch`; new `BashToolEnv` construction with streaming loader; remove `initialize()`/`bashInitMs` timing; register `setReadyHandler`; two-phase `bash_capabilities`.
- `src/agent/bash-tool-env.ts` — rewrite: lazy `ensureInitialized()` gate, injected `ModuleLoader`, `setReadyHandler`, fail-fast, JSPI probe in constructor. Replace `AssetServingInvoke` export with `ModuleLoader`.
- `src/agent/execution-env-adapter.ts` — `await ensureInitialized()` in `bashOps.exec` (Task 2); repoint README path in the "bash unavailable" error string (Task 4).
- `src/agent/pi-rpc-server.ts` — `await ensureInitialized()` in the `bash` case (Task 2); repoint README path in the "bash unavailable" error string (Task 4).
- `tests/bash-tool-env.test.ts` — rewrite to inject a mock `ModuleLoader`.
- `tests/pi-rpc-bash-capabilities.test.ts` — update `BashToolEnv` construction + `ensureInitialized()`.
- `scripts/fetch-wasm-bundle.mjs` — point output dir at `public/wasm/`; decouple the lockfile path from the output dir.
- `scripts/build-wasm-utils.sh` — point `DEST_DIR` at `public/wasm/`.
- `.gitignore` — ignore `public/wasm/*.wasm` + `public/wasm/*.stamp` instead of the `src-tauri/resources/wasm/` paths.
- `.github/actions/fetch-wasm/action.yml` — cache path → `public/wasm`.
- `.github/actions/build-wasm-utils/action.yml` — cache paths → `public/wasm`.
- `vite.config.ts` — extend `copyAgentOnlyToAndroidAssets` only, to copy `dist/wasm/` → Android assets `/wasm/`. (Dev-serve + dist-copy are handled by Vite's `public/` semantics — no custom serving plugin.)
- `src-tauri/tauri.conf.json` — CSP `connect-src 'none'` → `'self'`; remove `resources/wasm/*` glob from `bundle.resources`.
- `agent-only.html` — add a CSP `<meta>` tag with `connect-src 'self'`.
- `src-tauri/android/app/src/main/java/app/pidroid/AgentService.kt` — set `application/wasm` MIME for `.wasm` responses in `shouldInterceptRequest`.
- `src-tauri/src/lib.rs` — remove `mod asset_serving;` and the `asset_serving::asset_serving` handler registration.
- `src-tauri/build.rs` — remove the `wasm_bundles.rs` generation + WASM `rerun-if-changed` + optional-cfg block.

**Deleted:**
- `src-tauri/src/asset_serving.rs`.

**Created:**
- `tests/e2e/wasm-static-asset.spec.ts` — Playwright: assert `/wasm/wash.wasm` serves `200` + `Content-Type: application/wasm`.

---

## Task 1: Remove the `bashInitMs` boot-breakdown field

WASM compilation is no longer measured at boot (it's lazy), so the `bashInitMs` timing field is removed everywhere. This task is self-contained: it leaves the existing `await bashToolEnv.initialize([...])` call in place (just untimed), so the build stays green before the larger Task 2 rewrite.

**Files:**
- Modify: `src/pi-rpc/types.ts:325`
- Modify: `src/types/global.d.ts:14-15`
- Modify: `src/App.tsx:327`
- Modify: `src/agent/worker.ts:265-274,499,513`
- Modify: `tests/perf/baseline.ts:348,421,567`

- [ ] **Step 1: Remove the field from the Pi RPC event type**

In `src/pi-rpc/types.ts`, delete line 325 (`bashInitMs: number;`) from the `worker_boot_breakdown` event payload. After the edit, lines 322-327 read:

```ts
      persistMs: number;
      opfsInitMs: number;
      modelsJsonMs: number;
      authStorageMs: number;
      settingsMs: number;
      resourceLoaderMs: number;
```

- [ ] **Step 2: Remove the field from the global timings interface**

In `src/types/global.d.ts`, delete both the comment line 14 (`/** Time spent in BashToolEnv.initialize() — fetch + compile all WASM modules. */`) and line 15 (`bashInitMs: number;`). After the edit, lines 12-16 read:

```ts
  /** Time to prime the models.json sync handle + write it to OPFS. */
  modelsJsonMs: number;
  /** Time spent creating StrongholdAuthStorage. */
  authStorageMs: number;
```

- [ ] **Step 3: Remove the field from the App.tsx handler**

In `src/App.tsx`, delete line 327 (`bashInitMs: ev.bashInitMs,`). After the edit, lines 324-329 read:

```tsx
            persistMs: ev.persistMs,
            opfsInitMs: ev.opfsInitMs,
            modelsJsonMs: ev.modelsJsonMs,
            authStorageMs: ev.authStorageMs,
            settingsMs: ev.settingsMs,
            resourceLoaderMs: ev.resourceLoaderMs,
```

- [ ] **Step 4: Remove the timing capture + emit in worker.ts**

In `src/agent/worker.ts`, remove the `t0BashInit` capture (line 265) and the `bashInitMs` computation (line 274). Replace lines 263-274:

```ts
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
```

with:

```ts
  const bashToolEnv = new BashToolEnv(invoke as AssetServingInvoke);
  await bashToolEnv.initialize([
    "wash.wasm",
    "coreutils.wasm",
    "findutils.wasm",
    "diffutils.wasm",
    "ripgrep.wasm",
  ]);
```

Then in the `worker_boot_breakdown` emit, delete line 499 (`bashInitMs,`). After the edit, lines 496-502 read:

```ts
    persistMs,
    opfsInitMs,
    modelsJsonMs,
    authStorageMs,
    settingsMs,
    resourceLoaderMs,
    sessionManagerMs,
```

And in the console.log, change line 513 from:

```ts
      ` modelsJson=${modelsJsonMs.toFixed(0)} bashInit=${bashInitMs.toFixed(0)}` +
```

to:

```ts
      ` modelsJson=${modelsJsonMs.toFixed(0)}` +
```

- [ ] **Step 5: Remove the field + log lines from the perf baseline**

In `tests/perf/baseline.ts`:
- Delete line 348 (`bashInitMs: number;`) from the `WorkerBootBreakdown` interface.
- In the inline log (line 421), change `` ` modelsJson=${b.modelsJsonMs.toFixed(0)} bashInit=${b.bashInitMs.toFixed(0)}` + `` to `` ` modelsJson=${b.modelsJsonMs.toFixed(0)}` + ``.
- Delete the table-row line 567 entirely: `console.log(\`| BashToolEnv.initialize (WASM fetch+compile, parallel) | ${b.bashInitMs.toFixed(0)} ms |\`);`

- [ ] **Step 6: Type-check**

Run: `npm run build`
Expected: PASS (`tsc --noEmit` reports no errors; no remaining reference to `bashInitMs`).

- [ ] **Step 7: Verify no stragglers**

Run: `npx tsc --noEmit && grep -rn "bashInitMs" src tests || echo "clean"`
Expected: prints `clean` (no matches).

- [ ] **Step 8: Run the default suite**

Run: `npm test`
Expected: PASS (no test asserted on `bashInitMs`; the field's removal is type-only).

- [ ] **Step 9: Commit**

```bash
git add src/pi-rpc/types.ts src/types/global.d.ts src/App.tsx src/agent/worker.ts tests/perf/baseline.ts
git commit -m "refactor(perf): drop bashInitMs boot-breakdown field (WASM compile is now lazy)"
```

---

## Task 2: Lazy, self-streaming `BashToolEnv` + call sites

Rewrite `BashToolEnv` so it compiles WASM modules lazily on first bash use via an injected streaming `ModuleLoader`, exposes an idempotent `ensureInitialized()` gate and a one-shot `setReadyHandler`, and fails fast (no byte fetch fallback). Wire the worker to construct it with a `compileStreaming` loader over `/wasm/<name>`, emit `bash_capabilities` in two phases, and `await ensureInitialized()` at both bash call sites. This is one atomic task because the constructor signature change touches the worker, both call sites, and both test files simultaneously.

**Files:**
- Rewrite: `src/agent/bash-tool-env.ts`
- Modify: `src/agent/worker.ts:14-18,82-83,259-281,458-489`
- Modify: `src/agent/execution-env-adapter.ts:151-163`
- Modify: `src/agent/pi-rpc-server.ts:1057-1066`
- Rewrite: `tests/bash-tool-env.test.ts`
- Modify: `tests/pi-rpc-bash-capabilities.test.ts:56-110`

- [ ] **Step 1: Write the failing tests for the new `BashToolEnv` API**

Replace the entire contents of `tests/bash-tool-env.test.ts` with:

```ts
import { describe, expect, it, vi, beforeEach, afterEach } from "vitest";
import { BashToolEnv, type ModuleLoader } from "../src/agent/bash-tool-env";

// A trivial valid module the mock loader can resolve. Compiled lazily so the
// test environment (Node) can produce a real WebAssembly.Module instance.
const TINY_WAT_BYTES = new Uint8Array([
  0, 97, 115, 109, 1, 0, 0, 0, // \0asm + version 1
]);

async function realModule(): Promise<WebAssembly.Module> {
  return WebAssembly.compile(TINY_WAT_BYTES);
}

describe("BashToolEnv", () => {
  let originalPromising: unknown;

  beforeEach(() => {
    originalPromising = (WebAssembly as Record<string, unknown>).promising;
  });

  afterEach(() => {
    (WebAssembly as Record<string, unknown>).promising = originalPromising;
  });

  it("probes JSPI in the constructor and is degraded when absent", () => {
    (WebAssembly as Record<string, unknown>).promising = undefined;
    const loader: ModuleLoader = vi.fn();
    const env = new BashToolEnv(["wash.wasm"], loader);
    expect(env.degraded).toBe(true);
  });

  it("does not call the loader when degraded", async () => {
    (WebAssembly as Record<string, unknown>).promising = undefined;
    const loader = vi.fn() as unknown as ModuleLoader;
    const env = new BashToolEnv(["wash.wasm"], loader);
    await env.ensureInitialized();
    expect(loader).not.toHaveBeenCalled();
    expect(env.getModule("wash.wasm")).toBeUndefined();
  });

  it("compiles each module via the loader on ensureInitialized()", async () => {
    (WebAssembly as Record<string, unknown>).promising = (fn: Function) => fn;
    const loader = vi.fn(async (_name: string) => realModule());
    const env = new BashToolEnv(["wash.wasm", "coreutils.wasm"], loader);
    await env.ensureInitialized();
    expect(env.degraded).toBe(false);
    expect(loader).toHaveBeenCalledWith("wash.wasm");
    expect(loader).toHaveBeenCalledWith("coreutils.wasm");
    expect(env.getModule("wash.wasm")).toBeInstanceOf(WebAssembly.Module);
    expect(env.getModule("coreutils.wasm")).toBeInstanceOf(WebAssembly.Module);
  });

  it("ensureInitialized() is idempotent — loader runs exactly once per module", async () => {
    (WebAssembly as Record<string, unknown>).promising = (fn: Function) => fn;
    const loader = vi.fn(async (_name: string) => realModule());
    const env = new BashToolEnv(["wash.wasm"], loader);
    await Promise.all([env.ensureInitialized(), env.ensureInitialized()]);
    await env.ensureInitialized();
    expect(loader).toHaveBeenCalledTimes(1);
  });

  it("fails fast: a rejected module is recorded in failed, others still load", async () => {
    (WebAssembly as Record<string, unknown>).promising = (fn: Function) => fn;
    const loader = vi.fn(async (name: string) => {
      if (name === "missing.wasm") throw new Error("not bundled");
      return realModule();
    });
    const env = new BashToolEnv(["wash.wasm", "missing.wasm"], loader);
    await env.ensureInitialized();
    const caps = env.getCapabilities();
    expect(caps.degraded).toBe(false);
    expect(caps.loaded).toEqual(["wash.wasm"]);
    expect(caps.failed).toEqual([{ name: "missing.wasm", reason: "not bundled" }]);
    expect(env.getModule("missing.wasm")).toBeUndefined();
  });

  it("getCapabilities() before init reports degraded flag with empty arrays", () => {
    (WebAssembly as Record<string, unknown>).promising = (fn: Function) => fn;
    const loader = vi.fn(async (_name: string) => realModule());
    const env = new BashToolEnv(["wash.wasm"], loader);
    const caps = env.getCapabilities();
    expect(caps.degraded).toBe(false);
    expect(caps.loaded).toEqual([]);
    expect(caps.failed).toEqual([]);
  });

  it("ready handler fires exactly once after the first ensureInitialized()", async () => {
    (WebAssembly as Record<string, unknown>).promising = (fn: Function) => fn;
    const loader = vi.fn(async (_name: string) => realModule());
    const env = new BashToolEnv(["wash.wasm"], loader);
    const handler = vi.fn();
    env.setReadyHandler(handler);
    await env.ensureInitialized();
    await env.ensureInitialized();
    expect(handler).toHaveBeenCalledTimes(1);
    expect(handler).toHaveBeenCalledWith({
      degraded: false,
      loaded: ["wash.wasm"],
      failed: [],
    });
  });

  it("does not throw when no ready handler is registered", async () => {
    (WebAssembly as Record<string, unknown>).promising = (fn: Function) => fn;
    const loader = vi.fn(async (_name: string) => realModule());
    const env = new BashToolEnv(["wash.wasm"], loader);
    await expect(env.ensureInitialized()).resolves.toBeUndefined();
  });
});
```

- [ ] **Step 2: Run the new tests to verify they fail**

Run: `npx vitest run tests/bash-tool-env.test.ts`
Expected: FAIL — `BashToolEnv` constructor still takes `(invoke)`, has no `ensureInitialized`/`setReadyHandler`, and `ModuleLoader` is not exported.

- [ ] **Step 3: Rewrite `BashToolEnv`**

Replace the entire contents of `src/agent/bash-tool-env.ts` with:

```ts
/**
 * BashToolEnv — lazy WASM module loader + JSPI capability check.
 *
 * Owned by the Agent Worker. Probes JSPI in the constructor; if unavailable,
 * sets `degraded` and BashOperations.exec must throw an actionable error.
 *
 * WASM modules are NOT compiled at construction. The first call to
 * `ensureInitialized()` — triggered lazily by the first bash command —
 * compiles every allowlisted module in parallel via the injected
 * `ModuleLoader`. The worker injects a loader that streams same-origin static
 * assets (`/wasm/<name>`) through `WebAssembly.compileStreaming`, so V8's
 * persistent code cache can skip recompilation on warm restarts.
 *
 * Loading is fail-fast: a module that fails to compile is recorded in `failed`
 * and surfaced via getCapabilities(); there is no byte-fetch fallback.
 */

export type ModuleLoader = (name: string) => Promise<WebAssembly.Module>;

export interface BashCapabilities {
  degraded: boolean;
  loaded: string[];
  failed: Array<{ name: string; reason: string }>;
}

export class BashToolEnv {
  private readonly modules = new Map<string, WebAssembly.Module>();
  degraded = false;
  private _loaded: string[] = [];
  private _failed: Array<{ name: string; reason: string }> = [];
  private _initPromise: Promise<void> | undefined;
  private _readyHandler: ((caps: BashCapabilities) => void) | undefined;
  private _readyFired = false;

  constructor(
    private readonly names: readonly string[],
    private readonly compile: ModuleLoader,
  ) {
    // JSPI probe is synchronous so getCapabilities() at boot (before any
    // compile) reports the correct `degraded` flag immediately.
    if (
      typeof (WebAssembly as { promising?: unknown }).promising !== "function"
    ) {
      this.degraded = true;
    }
  }

  /**
   * Idempotent async gate. The first caller triggers compilation of every
   * module; concurrent and subsequent callers await the same promise, which
   * resolves immediately once compilation has completed. No-op when degraded.
   */
  ensureInitialized(): Promise<void> {
    if (this._initPromise === undefined) {
      this._initPromise = this._initialize();
    }
    return this._initPromise;
  }

  private async _initialize(): Promise<void> {
    if (this.degraded) {
      this._fireReady();
      return;
    }
    // Each binary is independent — compile them concurrently. compileStreaming
    // overlaps network + compilation per module, so the wall-clock cost is
    // roughly max(loadᵢ) rather than the serial sum.
    const results = await Promise.allSettled(
      this.names.map(async (name) => {
        const module = await this.compile(name);
        return { name, module };
      }),
    );
    for (let idx = 0; idx < results.length; idx++) {
      const result = results[idx]!;
      if (result.status === "fulfilled") {
        this.modules.set(result.value.name, result.value.module);
        this._loaded.push(result.value.name);
      } else {
        // Fail fast per module: record the failure and surface it via
        // getCapabilities(). bashOps.exec throws a specific error only when an
        // attempt to use a missing binary is made (getModule returns undefined).
        const name = this.names[idx]!;
        const reason =
          result.reason instanceof Error
            ? result.reason.message
            : String(result.reason);
        console.warn(`[BashToolEnv] failed to load ${name}: ${reason}`);
        this._failed.push({ name, reason });
      }
    }
    this._fireReady();
  }

  /**
   * Registers a one-shot callback fired exactly once, immediately after the
   * first ensureInitialized() resolves. The worker uses this to emit the full
   * bash_capabilities event after lazy init; the boot-time event carries only
   * the degraded flag with empty module lists.
   */
  setReadyHandler(handler: (caps: BashCapabilities) => void): void {
    this._readyHandler = handler;
  }

  private _fireReady(): void {
    if (this._readyFired) return;
    this._readyFired = true;
    this._readyHandler?.(this.getCapabilities());
  }

  getModule(name: string): WebAssembly.Module | undefined {
    return this.modules.get(name);
  }

  /**
   * Returns a summary of which binaries loaded and which failed. Before
   * ensureInitialized() resolves, `loaded` and `failed` are empty; `degraded`
   * is always accurate (set in the constructor).
   */
  getCapabilities(): BashCapabilities {
    return {
      degraded: this.degraded,
      loaded: [...this._loaded],
      failed: [...this._failed],
    };
  }
}
```

- [ ] **Step 4: Run the new tests to verify they pass**

Run: `npx vitest run tests/bash-tool-env.test.ts`
Expected: PASS (all 8 tests green).

- [ ] **Step 5: Capture `nativeFetch` before the fetch polyfill in worker.ts**

In `src/agent/worker.ts`, after line 18 (`(globalThis as any).fetch = llmFetch;`), insert:

```ts
// Capture the WebView's native fetch BEFORE the llm-fetch polyfill overwrites
// globalThis.fetch. BashToolEnv's compileStreaming loader uses this to fetch
// same-origin WASM static assets (/wasm/<name>); routing those through the LLM
// proxy polyfill would fail the URL allowlist.
const nativeFetch = (globalThis as { fetch: typeof fetch }).fetch.bind(globalThis);
```

Wait — `globalThis.fetch` has already been overwritten by line 18. Move the capture BEFORE line 18 instead. Replace lines 17-18:

```ts
import { llmFetch, setLlmActiveProvider } from "./llm-fetch";
(globalThis as any).fetch = llmFetch;
```

with:

```ts
import { llmFetch, setLlmActiveProvider } from "./llm-fetch";
// Capture the WebView's native fetch BEFORE the llm-fetch polyfill overwrites
// globalThis.fetch. BashToolEnv's compileStreaming loader uses this to fetch
// same-origin WASM static assets (/wasm/<name>); routing those through the LLM
// proxy polyfill would fail the URL allowlist.
const nativeFetch = (globalThis as { fetch: typeof fetch }).fetch.bind(globalThis);
(globalThis as any).fetch = llmFetch;
```

- [ ] **Step 6: Remove the `AssetServingInvoke` import**

In `src/agent/worker.ts`, delete line 83 (`import type { AssetServingInvoke } from "./bash-tool-env";`). Keep line 82 (`import { BashToolEnv } from "./bash-tool-env";`).

- [ ] **Step 7: Replace the `BashToolEnv` construction in worker.ts**

In `src/agent/worker.ts`, replace lines 259-281 (the Phase 3b construction block from the `// Phase 3b:` comment through `registerModuleAccessor(...)`). The current block is:

```ts
  // Phase 3b: Instantiate BashToolEnv and ToolPool. BashToolEnv probes JSPI and
  // fetches/compiles WASM modules via Tauri asset_serving. ToolPool manages a
  // fixed pool of tool workers. Both are passed to ExecutionEnvAdapter.
  //
  // Optimization: compile all WASM modules in parallel with Promise.all instead
  // of serially. Saves roughly (N-1) * avg_compile_latency on cold boot.
  const bashToolEnv = new BashToolEnv(invoke as AssetServingInvoke);
  await bashToolEnv.initialize([
    "wash.wasm",
    "coreutils.wasm",
    "findutils.wasm",
    "diffutils.wasm",
    "ripgrep.wasm",
  ]);

  // Capture capabilities immediately after initialize() so the per-binary
  // load results are available to emit once the Pi RPC server is ready.
  const bashCapabilities = bashToolEnv.getCapabilities();
  // Register the module accessor so the spawn handler can retrieve compiled
  // modules by name when building the "run" message for the child worker.
  registerModuleAccessor((name) => bashToolEnv.getModule(name));
```

Replace it with:

```ts
  // Phase 3b: Instantiate BashToolEnv and ToolPool. BashToolEnv runs only the
  // synchronous JSPI probe at construction; WASM modules are compiled lazily on
  // the first bash command (see ensureInitialized()). The loader streams each
  // module as a same-origin static asset (/wasm/<name>) through compileStreaming
  // so V8's persistent code cache skips recompilation on warm restarts.
  const bashToolEnv = new BashToolEnv(
    ["wash.wasm", "coreutils.wasm", "findutils.wasm", "diffutils.wasm", "ripgrep.wasm"],
    (name) => WebAssembly.compileStreaming(nativeFetch(`/wasm/${name}`)),
  );
  // Register the module accessor so the spawn handler can retrieve compiled
  // modules by name when building the "run" message for the child worker.
  registerModuleAccessor((name) => bashToolEnv.getModule(name));
```

- [ ] **Step 8: Register `setReadyHandler` after the RPC server is created**

In `src/agent/worker.ts`, immediately after the `const rpcServerMs = t() - t0RpcServer;` line (currently line 472), insert:

```ts

  // Emit a second bash_capabilities once lazy init completes (on the first bash
  // command), carrying the full per-module loaded/failed lists. The boot-time
  // event below carries only the degraded flag with empty lists. The handler is
  // registered here (after the server exists) and before any bash command can
  // arrive, so it is always set before it fires.
  bashToolEnv.setReadyHandler((caps) => {
    server!.emit({ type: "bash_capabilities", ...caps });
  });
```

- [ ] **Step 9: Make the boot-time `bash_capabilities` emit use live capabilities**

In `src/agent/worker.ts`, replace the boot-time emit (currently lines 486-489):

```ts
  server.emit({
    type: "bash_capabilities",
    ...bashCapabilities,
  });
```

with:

```ts
  server.emit({
    type: "bash_capabilities",
    ...bashToolEnv.getCapabilities(),
  });
```

(`bashCapabilities` no longer exists; `getCapabilities()` here returns `{ degraded, loaded: [], failed: [] }` because init hasn't run yet.)

- [ ] **Step 10: `await ensureInitialized()` in the adapter's `bashOps.exec`**

In `src/agent/execution-env-adapter.ts`, in `bashOps.exec`, after the `degraded` check (the `if (this.bashToolEnv.degraded) { ... }` block ending at line 157) and before `const washModule = this.bashToolEnv.getModule("wash.wasm");`, insert:

```ts
      // Lazily compile WASM modules on first bash use. Idempotent: subsequent
      // calls resolve immediately. The degraded check above short-circuits
      // before this, so init never runs when JSPI is unavailable.
      await this.bashToolEnv.ensureInitialized();
```

- [ ] **Step 11: `await ensureInitialized()` in the pi-rpc-server `bash` case**

In `src/agent/pi-rpc-server.ts`, in the `case "bash":` block, after the `degraded` check (the `if (options.bashToolEnv.degraded) { ... return; }` block ending at line 1065) and before `const washModule = options.bashToolEnv.getModule("wash.wasm");`, insert:

```ts
        // Lazily compile WASM modules on first bash use (idempotent).
        await options.bashToolEnv.ensureInitialized();
```

- [ ] **Step 12: Update the `BashToolEnv` construction in pi-rpc-bash-capabilities.test.ts**

In `tests/pi-rpc-bash-capabilities.test.ts`, the `BashToolEnv.getCapabilities()` describe block (lines 56-110) constructs the env with the old API. Read that block and replace each `new BashToolEnv(vi.fn() as unknown as AssetServingInvoke)` construction with the new signature, and each `await env.initialize([...names])` with `await env.ensureInitialized()`, passing the names to the constructor. For example, a block that currently reads:

```ts
    const env = new BashToolEnv(invoke as unknown as AssetServingInvoke);
    await env.initialize(["tiny-exit.wasm", "missing.wasm"]);
```

becomes:

```ts
    const loader: ModuleLoader = async (name) => {
      if (name === "tiny-exit.wasm") return WebAssembly.compile(TINY_EXIT_BYTES);
      throw new Error("not bundled");
    };
    const env = new BashToolEnv(["tiny-exit.wasm", "missing.wasm"], loader);
    await env.ensureInitialized();
```

Update the import at the top of the file from `import { BashToolEnv, type AssetServingInvoke } from "...";` to `import { BashToolEnv, type ModuleLoader } from "...";` (drop `AssetServingInvoke`; keep `TINY_EXIT_BYTES` if the file defines it). Set `WebAssembly.promising` to a function in the relevant `beforeEach`/test so the env is not degraded. Adjust assertions to the per-test loader's success/failure mapping.

- [ ] **Step 13: Run both affected unit suites**

Run: `npx vitest run tests/bash-tool-env.test.ts tests/pi-rpc-bash-capabilities.test.ts`
Expected: PASS.

- [ ] **Step 14: Full type-check**

Run: `npm run build`
Expected: PASS — no remaining reference to `AssetServingInvoke` or `initialize(`.

- [ ] **Step 15: Verify no stragglers**

Run: `grep -rn "AssetServingInvoke\|bashToolEnv.initialize\|\.initialize(\[" src tests || echo "clean"`
Expected: prints `clean`.

- [ ] **Step 16: Run the default suite**

Run: `npm test`
Expected: PASS.

- [ ] **Step 17: Commit**

```bash
git add src/agent/bash-tool-env.ts src/agent/worker.ts src/agent/execution-env-adapter.ts src/agent/pi-rpc-server.ts tests/bash-tool-env.test.ts tests/pi-rpc-bash-capabilities.test.ts
git commit -m "feat(bash): lazy compileStreaming WASM loader with two-phase capabilities"
```

---

## Task 3: Remove the `asset_serving` Rust IPC command + WASM embedding

Delete `asset_serving.rs`, its module declaration and handler registration, and the `build.rs` WASM-embedding codegen. Remove the `resources/wasm/*` glob from `bundle.resources` (the WASM will be served as a frontend static asset, not a Tauri resource). This is the ~13 MB APK reduction. `BashToolEnv` no longer calls `asset_serving`, so nothing references it after Task 2.

**Ordering:** This task MUST run before the relocation in Task 4. While `asset_serving.rs`'s `include_bytes!("../resources/wasm/wash.wasm")` and `build.rs`'s embedding still reference `src-tauri/resources/wasm/`, moving those files out (Task 4) would break the Rust build. Removing the references here unblocks the move.

**Files:**
- Delete: `src-tauri/src/asset_serving.rs`
- Delete: `src-tauri/resources/wasm/tiny-exit.wasm`, `src-tauri/resources/wasm/tiny-exit.wat` (orphaned fixtures — only `asset_serving` used them)
- Modify: `src-tauri/src/lib.rs:2,88-89`
- Modify: `src-tauri/build.rs:8-25,27-73`
- Modify: `src-tauri/tauri.conf.json:34`

- [ ] **Step 1: Delete the source file**

```bash
git rm src-tauri/src/asset_serving.rs
```

- [ ] **Step 2: Remove the module declaration + handler registration**

In `src-tauri/src/lib.rs`, delete line 2 (`mod asset_serving;`). Then in the `invoke_handler!` macro, delete the `// asset_serving` comment (line 88) and the `asset_serving::asset_serving,` registration (line 89). After the edit, lines 86-90 read:

```rust
            llm_request::llm_request,
            llm_request::llm_set_active_provider,
            // deep_link
            deep_link::get_current_deep_link,
```

- [ ] **Step 3: Remove the WASM codegen from build.rs**

In `src-tauri/build.rs`, remove the WASM-embedding block. Delete lines 8-25 (the `rerun-if-changed` for wash/tiny-exit/coreutils/findutils/diffutils and the optional-cfg emission) and lines 27-73 (the `wasm_bundles.rs` generation). The `manifest_dir`/`out_dir` bindings are currently introduced at lines 29-30 (inside the deleted region) and are reused by the retained pi-coding-agent codegen, so re-introduce them at the top. After the edit, the body of `main()` after `tauri_build::build();` should read:

```rust
    let out_dir = env::var("OUT_DIR").expect("OUT_DIR not set by Cargo");
    let manifest_dir = env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR not set");

    // Bundled markdown / examples for pi-coding-agent.
    // Walk node_modules/@earendil-works/pi-coding-agent/{docs/**,examples/**,README.md}
    // and emit a sorted (path, include_bytes!) slice into $OUT_DIR/bundled_resources.rs.
    let pi_root = Path::new(&manifest_dir)
        .join("..")
        .join("node_modules")
        .join("@earendil-works")
        .join("pi-coding-agent");
```

(The rest of the pi-coding-agent block — from `let mut bundled` through the end of `main()` and the `enumerate_bundled` fn — is unchanged.)

- [ ] **Step 4: Delete the orphaned tiny-exit fixtures**

```bash
git rm src-tauri/resources/wasm/tiny-exit.wasm src-tauri/resources/wasm/tiny-exit.wat
```

(`tiny-exit.wasm`/`.wat` existed only as an `asset_serving` test fixture, now deleted. The dangling `!src-tauri/resources/wasm/tiny-exit.wasm` un-ignore line in `.gitignore` is harmless and is removed in Task 4's `.gitignore` rewrite.)

- [ ] **Step 5: Remove the WASM glob from bundle.resources**

In `src-tauri/tauri.conf.json`, change line 34 from:

```json
    "resources": ["resources/models.json", "resources/wasm/*"]
```

to:

```json
    "resources": ["resources/models.json"]
```

- [ ] **Step 6: Verify Rust compiles + tests pass**

Run: `cd src-tauri && cargo check && cargo test`
Expected: PASS — no reference to `asset_serving`, `wasm_bundles.rs`, `embedded_wasm`, or `optional_wasm` remains; the deleted `asset_serving` unit tests are gone.

- [ ] **Step 7: Verify no Rust stragglers**

Run: `grep -rn "asset_serving\|optional_wasm\|embedded_wasm\|wasm_bundles" src-tauri/src src-tauri/build.rs || echo "clean"`
Expected: prints `clean`.

- [ ] **Step 8: Commit**

```bash
git add src-tauri/src/lib.rs src-tauri/build.rs src-tauri/tauri.conf.json
git commit -m "refactor(rust): remove asset_serving IPC + WASM embedding (~13MB APK)"
```

---

## Task 4: Relocate bash WASM to `public/wasm/` (Vite auto-serves same-origin)

Move the WASM fetch/build output from `src-tauri/resources/wasm/` to `public/wasm/`, and move the committed `bundle.lock.json` + bundle `README.md` to `scripts/wasm/` (next to the scripts that consume them). Vite serves `public/` at the origin root in dev with the correct `application/wasm` MIME (derived from the file extension) and copies it verbatim into `dist/` at build, so `/wasm/<name>` resolves on the dev server (main app debug) and via `tauri://localhost` (desktop + Android release, from `dist/wasm/`) with **no custom serving code**. The single remaining custom build step is copying `dist/wasm/` into the Android service WebView's assets tree (`https://appassets.androidplatform.net`).

**Files:**
- Move: `src-tauri/resources/wasm/bundle.lock.json` → `scripts/wasm/bundle.lock.json`
- Move: `src-tauri/resources/wasm/README.md` → `scripts/wasm/README.md`
- Modify: `scripts/fetch-wasm-bundle.mjs:30-31`
- Modify: `scripts/build-wasm-utils.sh:112`
- Modify: `src/agent/execution-env-adapter.ts:161` (README path in error string)
- Modify: `src/agent/pi-rpc-server.ts:1072` (README path in error string)
- Modify: `.gitignore:44-46`
- Modify: `.github/actions/fetch-wasm/action.yml:13-14`
- Modify: `.github/actions/build-wasm-utils/action.yml:15-16`
- Modify: `vite.config.ts:4,83-123,224-229`

- [ ] **Step 1: Move the lockfile + README to `scripts/wasm/`; drop the now-empty source dir**

After Task 3 removed `tiny-exit.wasm`/`.wat`, the only remaining git-tracked files under `src-tauri/resources/wasm/` are `bundle.lock.json`, `README.md`, and a `.gitkeep`. Move the first two to `scripts/wasm/` and delete the `.gitkeep`, which leaves the directory empty and untracked:

```bash
mkdir -p scripts/wasm
git mv src-tauri/resources/wasm/bundle.lock.json scripts/wasm/bundle.lock.json
git mv src-tauri/resources/wasm/README.md scripts/wasm/README.md
git rm src-tauri/resources/wasm/.gitkeep
rm -rf src-tauri/resources/wasm
```

(`rm -rf` clears any gitignored `*.wasm`/`*.stamp` binaries left on disk so the empty directory disappears. The fetch/build scripts recreate `public/wasm/` on the next `wasm:prepare`.)

- [ ] **Step 2: Point the fetch script output at `public/wasm/`, repoint the lockfile**

In `scripts/fetch-wasm-bundle.mjs`, replace lines 30-31:

```js
const BUNDLE_DIR = resolve(REPO_ROOT, "src-tauri/resources/wasm");
const LOCK_PATH = join(BUNDLE_DIR, "bundle.lock.json");
```

with:

```js
// Binary output dir: a Vite public/ asset dir so the files are served at the
// origin root (/wasm/<name>) in dev and copied verbatim into dist/ at build.
const BUNDLE_DIR = resolve(REPO_ROOT, "public/wasm");
// Lockfile is the committed reproducibility input, kept next to this script.
// It lives outside public/ so Vite does not copy it into dist/.
const LOCK_PATH = resolve(REPO_ROOT, "scripts/wasm/bundle.lock.json");
```

Also update the header comment on line 3 (`// src-tauri/resources/wasm/bundle.lock.json.`) to `// scripts/wasm/bundle.lock.json.`. (`join` may now be unused — if `noUnusedLocals`-equivalent lint flags it, drop `join` from the `node:path` import on line 24. `mkdirSync(BUNDLE_DIR, { recursive: true })` on line 190 still creates `public/wasm/`.)

- [ ] **Step 3: Point the utils-build script output at `public/wasm/`**

In `scripts/build-wasm-utils.sh`, change line 112:

```bash
DEST_DIR="$REPO_ROOT/src-tauri/resources/wasm"
```

to:

```bash
DEST_DIR="$REPO_ROOT/public/wasm"
```

- [ ] **Step 4: Repoint the README path in the two "bash unavailable" error strings**

The README moved in Step 1, so the two fail-fast error strings that point a developer at it must update too. In `src/agent/execution-env-adapter.ts` (the `wash.wasm` guard, currently line 161) and `src/agent/pi-rpc-server.ts` (the `bash` case guard, currently line 1072), change the substring `src-tauri/resources/wasm/README.md` to `scripts/wasm/README.md`. After the edit, both read:

```
bash unavailable: wash.wasm not bundled (see scripts/wasm/README.md)
```

- [ ] **Step 5: Update `.gitignore`**

In `.gitignore`, replace lines 44-46:

```
src-tauri/resources/wasm/*.wasm
!src-tauri/resources/wasm/tiny-exit.wasm
src-tauri/resources/wasm/*.stamp
```

with:

```
public/wasm/*.wasm
public/wasm/*.stamp
```

(The `!src-tauri/resources/wasm/tiny-exit.wasm` un-ignore line is now dangling — Task 3 deleted `tiny-exit.wasm` — so it is removed here along with the other relocated globs.)

- [ ] **Step 6: Update the fetch-wasm CI cache path + key**

In `.github/actions/fetch-wasm/action.yml`, change line 13:

```yaml
        path: src-tauri/resources/wasm
```

to:

```yaml
        path: public/wasm
```

and change the cache key on line 14 (the lockfile moved in Step 1):

```yaml
        key: wasm-${{ hashFiles('src-tauri/resources/wasm/bundle.lock.json') }}
```

to:

```yaml
        key: wasm-${{ hashFiles('scripts/wasm/bundle.lock.json') }}
```

- [ ] **Step 7: Update the build-wasm-utils CI cache paths**

In `.github/actions/build-wasm-utils/action.yml`, change the two diffutils paths (lines 15-16):

```yaml
          src-tauri/resources/wasm/diffutils.wasm
          src-tauri/resources/wasm/diffutils.wasm.stamp
```

to:

```yaml
          public/wasm/diffutils.wasm
          public/wasm/diffutils.wasm.stamp
```

- [ ] **Step 8: Add the `existsSync` import in vite.config.ts**

In `vite.config.ts`, line 4 currently reads:

```ts
import { copyFileSync, mkdirSync, readdirSync, statSync } from "fs";
```

Change it to:

```ts
import { copyFileSync, existsSync, mkdirSync, readdirSync, statSync } from "fs";
```

- [ ] **Step 9: Copy `dist/wasm/` into Android assets**

In `vite.config.ts`, inside the `copyAgentOnlyToAndroidAssets` plugin's `closeBundle()`, after the `dist/assets/` copy block (after line 121's closing brace, still inside `closeBundle`), insert:

```ts

    // Copy dist/wasm/ to android assets/wasm/ so the service WebView can fetch
    // /wasm/<name> from https://appassets.androidplatform.net/ (WebViewAssetLoader).
    // dist/wasm/ exists because Vite copies public/wasm/ verbatim into dist/.
    const srcWasm = resolve(distDir, "wasm");
    const destWasm = resolve(androidAssetsDir, "wasm");
    if (existsSync(srcWasm)) {
      try {
        copyDirRecursive(srcWasm, destWasm);
        console.log(`[pidroid] copied dist/wasm/ → ${destWasm}`);
      } catch (err) {
        console.warn(
          `[pidroid] WARNING: could not copy dist/wasm/ to Android assets: ${err}`,
        );
      }
    }
```

(No new serving plugin and no `plugins:` array change — Vite's `public/` semantics handle dev-serve and dist-copy. The `224-229` line reference in **Files** is only because the plugins array is nearby; it is not edited in this task.)

- [ ] **Step 10: Move the already-fetched WASM into place + type-check/build**

Run: `npm run wasm:prepare && npm run build`
Expected: PASS (`tsc --noEmit` is clean after the Step 4 error-string edits). `wasm:prepare` now writes into `public/wasm/`; after the build, `dist/wasm/wash.wasm` exists (copied from `public/wasm/` by Vite).

- [ ] **Step 11: Verify the build emitted the WASM assets**

Run: `ls -1 public/wasm/ dist/wasm/`
Expected: both list `wash.wasm`, `coreutils.wasm`, `diffutils.wasm`, and any other present modules (`findutils.wasm`/`ripgrep.wasm` may be absent; that's fine). Confirm `bundle.lock.json` is NOT present in either listing.

- [ ] **Step 12: Verify the dev server serves the correct MIME**

Run (starts dev server, probes the endpoint, stops it):

```bash
npm run dev >/tmp/vite-wasm.log 2>&1 &
VITE_PID=$!
until curl -sf -o /dev/null http://localhost:1420/; do sleep 1; done
curl -sI http://localhost:1420/wasm/wash.wasm | grep -i "content-type"
kill $VITE_PID
```

Expected: prints `content-type: application/wasm` (Vite's static middleware sets it from the `.wasm` extension).

- [ ] **Step 13: Commit**

The `git mv`/`git rm` in Step 1 already staged the lockfile move, README move, and `.gitkeep` deletion; this adds the remaining edits and commits everything together:

```bash
git add scripts/fetch-wasm-bundle.mjs scripts/build-wasm-utils.sh src/agent/execution-env-adapter.ts src/agent/pi-rpc-server.ts .gitignore .github/actions/fetch-wasm/action.yml .github/actions/build-wasm-utils/action.yml vite.config.ts
git commit -m "feat(build): relocate bash WASM to public/wasm for same-origin serving"
```

---

## Task 5: Widen CSP + fix Android service-WebView WASM MIME

Widen `connect-src 'none'` → `'self'` so the same-origin `/wasm` fetch is permitted (CSP currently blocks all fetch, including same-origin). Add a matching CSP meta tag to `agent-only.html` (it has none today, but the service WebView must permit the same fetch). Set `application/wasm` on `.wasm` responses in the Android service WebView's `shouldInterceptRequest`, because `WebViewAssetLoader` serves unknown extensions with the wrong MIME and `compileStreaming` rejects anything that is not exactly `application/wasm`.

**Files:**
- Modify: `src-tauri/tauri.conf.json:21`
- Modify: `agent-only.html:8`
- Modify: `src-tauri/android/app/src/main/java/app/pidroid/AgentService.kt:512-520`

- [ ] **Step 1: Widen the main-app CSP**

In `src-tauri/tauri.conf.json`, change line 21 from:

```json
      "csp": "default-src 'self'; script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval'; connect-src 'none'; worker-src blob: 'self'"
```

to:

```json
      "csp": "default-src 'self'; script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval'; connect-src 'self'; worker-src blob: 'self'"
```

- [ ] **Step 2: Add a CSP meta tag to agent-only.html**

In `agent-only.html`, inside `<head>` (after line 7's comment, before `</head>` on line 8), insert:

```html
    <meta
      http-equiv="Content-Security-Policy"
      content="default-src 'self'; script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval'; connect-src 'self'; worker-src blob: 'self'"
    />
```

- [ ] **Step 3: Set `application/wasm` MIME in the service WebView interceptor**

In `src-tauri/android/app/src/main/java/app/pidroid/AgentService.kt`, replace the `shouldInterceptRequest` body (lines 513-520):

```kotlin
                    override fun shouldInterceptRequest(
                        view: WebView,
                        request: WebResourceRequest,
                    ): android.webkit.WebResourceResponse? {
                        // Serve all https://appassets.androidplatform.net/ requests
                        // from the APK assets directory via WebViewAssetLoader.
                        return assetLoader.shouldInterceptRequest(request.url)
                    }
```

with:

```kotlin
                    override fun shouldInterceptRequest(
                        view: WebView,
                        request: WebResourceRequest,
                    ): android.webkit.WebResourceResponse? {
                        // Serve all https://appassets.androidplatform.net/ requests
                        // from the APK assets directory via WebViewAssetLoader.
                        val response = assetLoader.shouldInterceptRequest(request.url)
                        // WebViewAssetLoader guesses MIME from the file extension and
                        // does not know .wasm, so it returns a generic type that
                        // WebAssembly.compileStreaming rejects. Force the exact type.
                        if (response != null && request.url.path?.endsWith(".wasm") == true) {
                            response.mimeType = "application/wasm"
                        }
                        return response
                    }
```

- [ ] **Step 4: Type-check (JS/TS unaffected, but confirm nothing broke)**

Run: `npm run build`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/tauri.conf.json agent-only.html src-tauri/android/app/src/main/java/app/pidroid/AgentService.kt
git commit -m "feat(csp): allow same-origin WASM fetch; serve .wasm as application/wasm on Android"
```

---

## Task 6: Playwright E2E — assert the WASM endpoint

Add an E2E test asserting `/wasm/wash.wasm` serves `200` with `Content-Type: application/wasm` against the real Vite stack Playwright uses. This is a fetch-level assertion that does not depend on JSPI being present in the test Chromium, so it is a reliable acceptance check for the serving pipeline. Also confirm the existing bash E2E specs still pass (bash is now lazy; boot no longer touches WASM).

**Files:**
- Create: `tests/e2e/wasm-static-asset.spec.ts`

- [ ] **Step 1: Write the endpoint assertion test**

Create `tests/e2e/wasm-static-asset.spec.ts`:

```ts
import { test, expect } from "@playwright/test";

test.describe("WASM static asset serving", () => {
  test("/wasm/wash.wasm serves 200 with application/wasm", async ({ request }) => {
    const res = await request.get("/wasm/wash.wasm");
    expect(res.status()).toBe(200);
    expect(res.headers()["content-type"]).toBe("application/wasm");
    const body = await res.body();
    expect(body.byteLength).toBeGreaterThan(0);
    // WASM magic number: \0asm
    expect([body[0], body[1], body[2], body[3]]).toEqual([0x00, 0x61, 0x73, 0x6d]);
  });
});
```

- [ ] **Step 2: Run the new E2E spec**

Run: `npx playwright test tests/e2e/wasm-static-asset.spec.ts`
Expected: PASS. (If `wash.wasm` is absent because `wasm:prepare` did not run in this environment, run `npm run wasm:prepare` first.)

- [ ] **Step 3: Run the existing bash E2E specs to check for regressions**

Run: `npm run test:e2e`
Expected: PASS. If a previously-passing spec asserted on a boot-time `bash_capabilities` event containing `failed` entries (the old eager path), update it: that event is now `{ degraded, loaded: [], failed: [] }` at boot, and the populated event arrives after the first bash command. Adjust such assertions to await the second `bash_capabilities` event (or to drive a bash command first).

- [ ] **Step 4: Commit**

```bash
git add tests/e2e/wasm-static-asset.spec.ts
git commit -m "test(e2e): assert /wasm/wash.wasm serves application/wasm"
```

---

## Task 7: Android verification + warm-boot acceptance + full suite

The core acceptance criterion — V8's persistent code cache must survive an Android app restart so warm boots skip recompilation — can only be verified on a real Android WebView. This task is mandatory per AGENTS.md (changes touch `src/agent/**`, `src-tauri/src/**`, `AgentService.kt`, `worker-tauri-*`). It also runs the full default + Rust suites for a final green check.

**Files:** none (verification only).

- [ ] **Step 1: Ensure WASM modules are present + Android gen dir exists**

Run: `npm run wasm:prepare`
Expected: `public/wasm/wash.wasm` (and the other modules) exist.

If `src-tauri/gen/android` is absent (fresh worktree), run `npm run android:init` first (see AGENTS.md — never symlink `gen` from another worktree).

- [ ] **Step 2: Confirm an emulator is running**

Run: `$HOME/Android/Sdk/platform-tools/adb devices`
Expected: at least one `device` line. If empty, start one: `emulator -list-avds` then `emulator -avd <name> -no-snapshot-load &` then `adb wait-for-device`. If you genuinely cannot start one, REPORT BLOCKED — do not silently skip.

- [ ] **Step 3: Run the fast Android bash subset**

Run: `npm run test:android:bash`
Expected: PASS (~90 s). This exercises the real path: lazy `ensureInitialized()` → `compileStreaming(fetch("/wasm/<name>"))` against the service WebView's `appassets` origin → `application/wasm` MIME → JSPI → bash runs. A failure here most likely means the MIME fix (Task 5 Step 3) or the Android assets copy (Task 4 Step 9) is wrong.

- [ ] **Step 4: Warm-boot code-cache acceptance check (manual/log-based)**

The V8 code cache is internal and not directly observable via a test API. Verify indirectly by confirming bash works on a second cold start of the same installed APK (the cache persists in the WebView's data dir):

```bash
# First launch already happened in Step 3 and ran a bash command (populates the
# V8 code cache). Now force-stop and relaunch WITHOUT clearing app data, then
# run a bash command again and confirm it still works.
$HOME/Android/Sdk/platform-tools/adb shell am force-stop app.pidroid
npm run test:android:bash
```

Expected: PASS again. Bash succeeding after a force-stop-without-clear confirms the static-asset + compileStreaming path is stable across restarts. (Note: `test:android` global setup force-stops + clears data between specs; this manual force-stop-only relaunch is the closest reproducible proxy for a warm boot. Record in the PR that the on-device code-cache benefit should be spot-checked with WebView devtools `chrome://inspect` → Network → `wash.wasm` showing `(from disk cache)` / reduced compile time on the second load.)

- [ ] **Step 5: Run the full default unit suite**

Run: `npm test`
Expected: PASS (zero failures).

- [ ] **Step 6: Run the Rust suite**

Run: `cd src-tauri && cargo test`
Expected: PASS.

- [ ] **Step 7: Final type-check + build**

Run: `npm run build`
Expected: PASS.

- [ ] **Step 8: Confirm the APK shrank (optional evidence)**

Run: `git stash list >/dev/null; ls -la src-tauri/gen/android/app/build/outputs/apk/**/*.apk 2>/dev/null || echo "build an APK to compare"`
Expected: if an APK was built in Step 3, note its size in the PR description and compare against `main` (the WASM is no longer `include_bytes!`-embedded into the Rust binary, ~13 MB smaller).

---

## Self-Review

**1. Spec coverage** (`docs/superpowers/specs/2026-06-08-wasm-static-asset-serving-design.md`):
- Static same-origin WASM serving → Task 4 (Vite `public/` dev-serve + dist-copy + Android assets copy).
- `compileStreaming` for V8 code cache → Task 2 (loader injection in worker.ts).
- Lazy init retained → Task 2 (`ensureInitialized` gate, two-phase `bash_capabilities`).
- Remove `asset_serving` + `include_bytes!` (~13 MB) → Task 3.
- Widen CSP `connect-src 'none'` → `'self'` → Task 5 (main app + agent-only.html).
- Android `.wasm` MIME fix → Task 5.
- No IDB cache, no compile fallback (fail-fast) → Task 2 (no fallback branch; `_failed` only).
- `bashInitMs` removal (boot no longer measures WASM) → Task 1.
- Verification-required items from the spec — "asset_serving's other consumers" (confirmed: only `BashToolEnv`, Task 3 deletes cleanly) and "whether CSP reaches the service WebView" (handled: agent-only.html gets its own CSP meta, Task 5 Step 2).
- WASM relocated to `public/wasm/` per the spec (Task 4) — a clean move (no remaining `src-tauri/resources/wasm/` consumers after Task 3), not a copy.
- "Future investigations" section (OPFS priming, extension loading, service-mode polling, sequential boot, `navigator.storage.persist`) — explicitly out of scope; carried in the spec, not this plan.

**2. Placeholder scan:** No `TBD`/`TODO`/"add error handling"/"similar to Task N". Every code step shows complete code. The one inherently manual step (Task 7 Step 4, warm-boot code-cache check) is explained with the exact commands and the reason a pure-test assertion is impossible (V8 code cache has no observable API).

**3. Type consistency:** `ModuleLoader = (name: string) => Promise<WebAssembly.Module>` defined in Task 2 Step 3, used identically in Task 2 Steps 1/7/12. `BashCapabilities` shape `{ degraded, loaded, failed }` unchanged from the current code, asserted consistently in tests. `setReadyHandler(handler: (caps: BashCapabilities) => void)` matches the worker's `(caps) => server!.emit({ type: "bash_capabilities", ...caps })`. Constructor `(names: readonly string[], compile: ModuleLoader)` matches every construction site (worker.ts, both tests). `ensureInitialized(): Promise<void>` matches both `await` call sites (adapter, pi-rpc-server).
