# WASM Static Asset Serving Design

**Date:** 2026-06-08
**Status:** Approved
**Motivation:** The Android app shows "Booting agent…" for several seconds on every launch, and bash WASM modules are recompiled from scratch on every cold start. WASM compilation is the single largest boot-time cost. Serving WASM as static, same-origin assets and compiling them with `WebAssembly.compileStreaming` lets V8 populate its persistent code cache, so warm boots skip recompilation entirely on Android and desktop. It also removes ~13 MB of WASM bytes duplicated inside the Rust binary.

> **Supersedes:** the unmerged `2026-06-07-wasm-lazy-init-and-caching` design (branch `worktree-bridge-cse_01Kj7vJLmnB2cEw41duU5Nco`). That design added an IndexedDB cache of compiled `WebAssembly.Module` objects, which **does not work on the Android WebView** (`WebAssembly.Module` is not structured-cloneable there — `DataCloneError`). V8's streaming code cache replaces it on all platforms. The lazy-initialization half of that design is **good and carried forward here**. The IDB half is dropped.

---

## Goals

1. Serve the five bash WASM modules (`wash`, `coreutils`, `findutils`, `diffutils`, `ripgrep`) as static same-origin assets fetched by the WebView, and compile them with `WebAssembly.compileStreaming` so V8's code cache persists compiled bytecode across app restarts.
2. Keep WASM compilation off the boot critical path via lazy initialization (compile on first bash use, not at boot).
3. Remove the `asset_serving` Rust IPC path and the `include_bytes!` WASM embedding, so WASM bytes exist exactly once (in the asset bundle), shrinking the APK by ~13 MB.

## Non-goals

- Reducing any other boot phase (see § Future investigations — carried forward from the superseded design).
- Any IndexedDB / application-managed module cache. V8's streaming code cache is the only cache; we do not manage it.
- A compile fallback. If `compileStreaming` fails for a module, that module is marked failed and bash reports `degraded` — fail fast, fail clear. No fetch-bytes-and-compile fallback, no IPC fallback.

---

## Architecture

### Serving pipeline — `public/wasm/` as single source of truth

The five `.wasm` files become Vite static assets:

- **`wasm:prepare`** (the existing npm script that fetches/builds the modules) outputs to **`public/wasm/*.wasm`** instead of `src-tauri/resources/wasm/*.wasm`.
- Vite serves `public/` at the document root, so `/wasm/wash.wasm` resolves under `npm run dev` and `npm run tauri dev` (Vite dev server, `http://localhost:1420`) with no extra config.
- On `npm run build`, Vite copies `public/wasm/` into `dist/wasm/` automatically.
- **Desktop release:** Tauri's asset protocol serves `dist/` (it is `frontendDist`), so the modules are reachable at `tauri://localhost/wasm/wash.wasm`.
- **Android:** the existing post-build Vite plugin `copyAgentOnlyToAndroidAssets` (in `vite.config.ts`) is **extended** to also copy `dist/wasm/` → `<android-assets>/wasm/`. It currently only copies `dist/agent-only.html` and `dist/assets/`, so a new `dist/wasm/` directory would otherwise be dropped. `WebViewAssetLoader` then serves the files at `https://appassets.androidplatform.net/wasm/wash.wasm`.

In every environment the WASM is **same-origin with the document** that hosts the agent worker, which is what makes a single relative URL (`/wasm/<name>.wasm`) and `connect-src 'self'` work uniformly.

### `BashToolEnv` — lazy init + injected streaming loader

`BashToolEnv` no longer knows about Tauri IPC or asset serving. It receives an injected loader and a list of module names.

**Constructor:**

```ts
constructor(
  private readonly names: readonly string[],
  private readonly compile: (name: string) => Promise<WebAssembly.Module>,
) { /* synchronous JSPI probe: sets this.degraded */ }
```

The constructor does only the synchronous JSPI probe (`typeof WebAssembly.promising === "function"`) and sets `this.degraded`. No async work, no network, no `invoke`.

**`ensureInitialized(): Promise<void>` (idempotent gate):** First call invokes the private `initialize()` and stores the promise; every later call — including concurrent calls before the first resolves — awaits that same promise. After it resolves, returns immediately.

**`initialize()` (private):** Compiles all modules in parallel via `Promise.allSettled(names.map(n => this.compile(n)))`. Each fulfilled module is stored in the module map and recorded in `_loaded`; each rejected module is recorded in `_failed` with its reason. No retry, no fallback. After settling, fires the ready handler (once).

**`setReadyHandler(fn: (caps: BashCapabilities) => void)`:** Registers a one-shot callback that fires exactly once, immediately after the first `ensureInitialized()` resolves. Used by `worker.ts` to emit the full `bash_capabilities` event once modules are known.

**`getCapabilities(): BashCapabilities`:** Returns `{ degraded, loaded, failed }`. Before init, `loaded`/`failed` are empty; the `degraded` flag (JSPI probe) is valid immediately.

**`getModule(name): WebAssembly.Module | undefined`:** Unchanged; returns `undefined` until init populates the map.

**Removed from the superseded design:** all IDB methods (`_idbGet`, `_idbPut`, `_idbKey`), the `__PIDROID_APP_VERSION__` build constant, and the `fake-indexeddb` dev dependency. They are not reintroduced.

### `worker.ts` — capture native fetch, inject loader

Before the existing `globalThis.fetch = llmFetch` polyfill, capture the real fetch:

```ts
const nativeFetch = globalThis.fetch.bind(globalThis);
```

This is the only place the native fetch is exposed. It is CSP-bound to same-origin (see § Security). Construct the env with a **narrow loader**, not raw fetch:

```ts
const bashToolEnv = new BashToolEnv(
  ["wash", "coreutils", "findutils", "diffutils", "ripgrep"],
  (name) => WebAssembly.compileStreaming(nativeFetch(`/wasm/${name}.wasm`)),
);
```

`/wasm/...` is an absolute-path URL resolved against the document origin (service WebView origin on Android, `tauri://localhost` on desktop, `localhost:1420` in dev) — not against the worker script URL. One code path everywhere.

**Boot path:**
- Retained: `new BashToolEnv(...)` (JSPI probe), `registerModuleAccessor((name) => bashToolEnv.getModule(name))`, and the other registrations.
- Removed: any `await bashToolEnv.initialize(...)` on the boot path and its timing capture. WASM compilation no longer blocks boot.
- `bash_capabilities` at boot: emitted right after the RPC server starts, using `bashToolEnv.getCapabilities()` — `{ degraded, loaded: [], failed: [] }`. Preserves the protocol contract and the replay-buffer guarantee for late subscribers.
- `bash_capabilities` after first init: `bashToolEnv.setReadyHandler((caps) => server.emit({ type: "bash_capabilities", ...caps }))`, registered after the server exists. Fires once when the first bash command triggers init.

### Call sites — `pi-rpc-server.ts` and `execution-env-adapter.ts`

Both the `bash` RPC handler and `BashOperations.exec()` add `await bashToolEnv.ensureInitialized()` before using a module. The existing `degraded` check (JSPI probe result) remains valid without init and may stay where it is. The first caller pays compilation; all others pass through immediately.

### Rust + config removals

- Delete `src-tauri/src/asset_serving.rs` and its command registration **after confirming WASM loading is its only consumer**. The original investigation noted a sibling `read_resource`; verify whether anything else (extensions, models.json, fonts) still needs resource-by-IPC. Remove only the WASM-exclusive surface; if `asset_serving` has other consumers, narrow it rather than delete it.
- Remove the `include_bytes!` WASM embeddings and any `build.rs` WASM wiring that exists solely to feed them.
- Remove `bundle.resources: ["resources/wasm/*"]` from `src-tauri/tauri.conf.json` (the bytes now ship via the frontend asset bundle).

### CSP

`src-tauri/tauri.conf.json` `app.security.csp`: change `connect-src 'none'` → `connect-src 'self'`. Full target string:

```
default-src 'self'; script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval'; connect-src 'self'; worker-src blob: 'self'
```

**Verify during implementation:** that this CSP actually reaches the **agent service WebView** created manually in `AgentService.kt` (via `WebViewAssetLoader`), not just the main Activity. Tauri's config CSP is injected into Tauri-managed windows; the service WebView may not inherit it. If it does not, set the CSP via a `<meta http-equiv="Content-Security-Policy">` tag in `agent-only.html` so the agent worker's document carries `connect-src 'self'`.

---

## Data flow

```
Worker boot:
  nativeFetch = globalThis.fetch.bind(globalThis)   ← capture BEFORE polyfill
  globalThis.fetch = llmFetch                        ← LLM polyfill (unchanged)
  new BashToolEnv(names, name => compileStreaming(nativeFetch("/wasm/"+name+".wasm")))
                                                     ← JSPI probe only, sync
  registerModuleAccessor(...)
  ... rest of boot (auth, settings, runtime, rpc server) ...
  server.emit(bash_capabilities)                     ← degraded=<probe>, loaded=[], failed=[]

First bash command:
  ensureInitialized()                                ← triggers initialize()
    Promise.allSettled(names.map(compile))           ← compileStreaming each, parallel
      fulfilled → modules.set(name), _loaded.push
      rejected  → _failed.push({name, reason})       ← FAIL FAST: no fallback
    readyHandler(caps) → server.emit(bash_capabilities)  ← full module list
  ... execute bash command (or report degraded) ...

Subsequent bash commands / warm restarts:
  ensureInitialized()                                ← resolves immediately
  compileStreaming hits V8 code cache                ← no recompile (the payoff)
```

---

## Security

Three deltas, all low-risk; the real security boundary stays in Rust (`llm_request` host allowlist, `fs_bridge` sandbox, OAuth endpoint allowlist — see `docs/architecture/security.md`).

1. **CSP `connect-src 'none'` → `'self'`.** Permits same-origin fetches only — exactly the bundled `/wasm/*.wasm` files. Every external origin stays blocked. There is no same-origin HTTP endpoint that returns secrets, and no external `connect-src` to exfiltrate to, so off-device data movement still must pass through the Rust allowlist. CSP `connect-src` was outermost defense-in-depth, not the load-bearing gate.

2. **Native fetch exposed to the WASM loader.** The captured `nativeFetch` is CSP-bound to same-origin. We hand `BashToolEnv` a *narrow* capability — `(name) => compileStreaming(nativeFetch("/wasm/"+name+".wasm"))` — not raw fetch, so the env can fetch its own bundled WASM and nothing else. The worker retains zero direct external network access; LLM traffic still goes through the `llmFetch` → `llm_request` Rust funnel.

3. **WASM bytes move from the Rust binary to the asset bundle.** They were already shipped in the APK; this de-duplicates them. No new exposure — the same bytes, served from the WebView's own asset origin instead of embedded and handed over IPC.

---

## Testing

### Unit tests (vitest, `tests/`)

- `BashToolEnv` rewritten to inject a mock loader:
  - **Success:** loader resolves fake modules → all names in `_loaded`, `getModule` returns them.
  - **Fail fast:** loader rejects one module → that name in `_failed` with reason, others in `_loaded`, **no fallback call** observed; `degraded` reflects the JSPI probe independently.
  - **Idempotent gate:** two `ensureInitialized()` calls before the first resolves → `initialize()` (loader invocation set) runs exactly once.
  - **Ready handler:** fires exactly once after first init; does not fire on later `ensureInitialized()`; does not fire if never registered.
- Delete all IDB / `fake-indexeddb` tests from the superseded design — that code no longer exists.
- `pi-rpc-bash-capabilities.test.ts`: boot-time `bash_capabilities` has `loaded: []`; a second event with the full list arrives after first bash execution.

### Playwright E2E

- Assert `/wasm/wash.wasm` is served from the app origin with `200` and `Content-Type: application/wasm` (the MIME type `compileStreaming` requires). The Vite dev server serves `public/wasm/`, so this needs `wasm:prepare` to have run — document that prerequisite in the test setup.
- A bash command succeeds end-to-end through the streaming-compile path.

### Android emulator (mandatory — touches `src/agent/**`, `vite.config.ts`, and Rust)

- `npm run test:android:bash` confirms `compileStreaming` works on the real WebView and bash runs at the new asset origin.
- **Warm-boot acceptance criterion (the crux):** run a bash command (compiles), then force-stop and relaunch the app, then run bash again, and confirm the second run does **not** recompile — observed via the boot/timing signal or a compile-path log marker. Option 1's entire payoff depends on the Android System WebView persisting V8's code cache across restarts; this is a property of the device's WebView build, not our code, so it must be verified on-device rather than assumed. If the cache does not persist, escalate and reconsider scope before shipping (the change is still correct and shrinks the APK, but the warm-boot win would be absent).

---

## Future investigations — other boot delay sources

Carried forward from the superseded design. Identified during boot-time analysis, **out of scope here**; each warrants its own design cycle.

### 1. OPFS handle priming (`opfsInitMs`)

`initOPFSStub()` walks the entire OPFS tree at boot and pre-opens a sync handle for every existing file. Scales with session history. Mitigations: lazy handle priming (open on first access), or capping pre-opened handles with LRU eviction.

### 2. Extension loading (`resourceLoaderMs`)

Ten-plus extensions (mobile-defaults, undo-redo, todo, web-fetch, session-share, samples) load and initialize at boot, apparently sequentially. Mitigations: parallel loading where there is no inter-dependency, or deferred loading of non-essential extensions (sample extensions especially).

### 3. Service mode polling latency

When the foreground service worker has not finished booting by the time the UI opens, `waitForAgentReady()` polls at a 300 ms interval, adding up to 300 ms of quantized waiting per cycle. An event-push readiness notification would eliminate the jitter.

### 4. Sequential boot phases

`worker.ts` boots strictly sequentially: OPFS migration → mount snapshot → storage persistence → OPFS init → approvals ledger → models.json write → auth storage → settings → resource loader → session manager → RPC server. Several phases are independent; parallelizing them could cut total boot time.

### 5. `navigator.storage.persist()` (`persistMs`)

A best-effort browser API call currently awaited at boot; on some Android/WebView builds it has measurable latency. It could be fire-and-forget since its result gates nothing.
