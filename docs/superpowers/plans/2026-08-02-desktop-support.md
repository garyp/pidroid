# Desktop Support — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** PiDroid runs as a real desktop app. Staged so that each task leaves the tree in a
better-than-before state and **two of the stages are independently useful**: after Task 1 the React UI
renders on Linux desktop, and after Task 2 the agent runs end to end there with ephemeral sessions.

**Architecture — the blocker is layered, and only the third layer is WebKit's:**

- **Layer 1 (ours, ~5 lines).** `src/agent/opfs-fs-root.ts:137-138` throws a bare `Error` with no
  `.code` into upstream `config.js`'s module-scope `catch`, which only swallows `ENOENT`. That single
  rethrow takes down `main.tsx`'s whole import graph. Task 1.
- **Layer 2 (ours, a driver).** With Layer 1 fixed the UI renders but the agent worker's `init()`
  rejects at the first `primeSyncHandle` (`src/agent/worker.ts:292`), because pi-coding-agent needs
  **synchronous** file reads and OPFS is the only sync backend we have. Tasks 2 and 3 supply a
  non-OPFS one — first in memory (ephemeral), then Rust-backed over `fs_bridge` (durable).
- **Layer 3 (WebKit's, and narrower than this repo used to document).** WebKitGTK has no
  `navigator.storage` (`StorageAPIEnabled` is Cocoa-only) and no OPFS sync-access-handle backend
  (`SharedFileHandle::create` is `#if !PLATFORM(COCOA) → nullopt` in every released GTK tag). Neither
  wry nor Tauri can flip those. **This layer is routed around, not fixed** — Tasks 2 and 3 do not
  need OPFS at all, and macOS/Windows do not have this layer in the first place (Task 7).

**Tech Stack:** TypeScript (worker-side fs drivers, `JsFsDriverSync`), Rust (`src-tauri/src/main.rs`,
existing `src-tauri/src/fs_bridge.rs` commands), `SharedArrayBuffer` + `Atomics.wait`, WebKitGTK /
`WebKitWebDriver` / `tauri-driver`, vitest, Playwright, `npm run test:desktop`.

**Spec / evidence base (read this first — it is where every measurement below comes from):**
[`../../../.superpowers/sdd/desktop-support-scoping.md`](../../../.superpowers/sdd/desktop-support-scoping.md)
**Handle-priming invariant this plan interacts with (read before Tasks 2-3):**
[`../specs/2026-07-21-opfs-handle-priming-separation-design.md`](../specs/2026-07-21-opfs-handle-priming-separation-design.md)
**Existing desktop harness (extended by Task 5):** [`../../../tests/desktop/README.md`](../../../tests/desktop/README.md)

---

## Status

**Not started.** This document is a plan, not a record. Nothing below has been implemented.

The "Findings" section is a summary of the 2026-08-02 scoping investigation, whose measurements were
taken by driving the **real debug Tauri binary** (`src-tauri/target/debug/pidroid`) through the
existing `tests/desktop/` WebDriver harness, plus a standalone GTK + WebKitGTK C harness. Every repo
`file:line` below was re-checked against the working tree while writing this plan. Everything in
"Tasks" is a proposal.

Investigation environment: Ubuntu 24.04, `libwebkit2gtk-4.1` **2.52.3**, Tauri 2.11.5 / wry 0.55.1.

---

## Findings this plan rests on

Each carries its source. Anything that was reasoned rather than measured is marked **UNVERIFIED** and
stays that way.

### F1 — the main-thread crash is ours, and fixing it renders the UI ✅ MEASURED

`src/agent/opfs-fs-root.ts:12` defines `NOT_AVAILABLE_MSG = "OPFS not available in this environment"`;
`:133-138` are the two stubs selected when `isOpfsEnv` (`:8-11`) is false:

```ts
function _stubAsync(): Promise<never> { return Promise.reject(new Error(NOT_AVAILABLE_MSG)); }
function _stubSync(): never { throw new Error(NOT_AVAILABLE_MSG); }
```

Neither error carries a `.code`. Upstream
`node_modules/@earendil-works/pi-coding-agent/dist/config.js:381-389` reads its own `package.json` at
**module scope** and swallows only `ENOENT`:

```js
try { pkg = JSON.parse(readFileSync(getPackageJsonPath(), "utf-8")); }
catch (e) { const err = e; if (err.code !== "ENOENT") throw e; }
```

`vite.config.ts:311` aliases `fs`/`node:fs` to `src/stubs/node-fs.ts`, so that read reaches our stub.
The rethrow escapes module evaluation and kills `main.tsx`'s import graph, reached through
`src/main.tsx` → `src/App.tsx` → `src/ui/ChatView.tsx` → `src/ui/slash-command-router.ts` →
`src/agent/prompt-args.ts` → upstream `prompt-templates.js` → `config.js`.

Measured in the real binary, before: one uncaught
`Error: OPFS not available in this environment` from the `prompt-templates` chunk, `#root` length 0.
After patching **only** that upstream `catch` (in gitignored `node_modules`, reverted afterwards):

```
FINAL={"errs":[],"text":"ChatSessionsSettingsDiagnostics(untitled)Sendinitialising…","len":1635}
```

**The React UI renders on Linux desktop** — tab bar, chat pane, send button, footer; zero console
errors. Note `existsSync` already returns `false` rather than throwing on the stub path
(`src/agent/opfs-fs-root.ts:8-11`'s `isOpfsEnv` swap), which is the semantics the read path is
missing: *a backend that cannot serve a file should report the file as missing.*

### F2 — the real blocker is the worker's first `primeSyncHandle` ✅ MEASURED

With the UI up, `window.__pidroidPerfTimings` after 25 s reported `workerReady: null`, and no `error`
fired on the main thread (worker promise rejections do not propagate to `window`). Instrumenting the
worker with `unhandledrejection`/`error`/`console.*` hooks installed before importing it:

```
cerr: [pidroid] agent worker initialization failed: Error: OPFS not available in this environment
STACK: _stubAsync@…/src/agent/opfs-fs-root.ts   init@…/src/agent/worker.ts
```

Ordering inside `init()`:

| step | line | on desktop today |
|---|---|---|
| `loadMountSnapshot()` | `src/agent/worker.ts:212` | **works** (`list_mounts` invoke succeeds, F8) |
| `createStrongholdCredentialStore()` | `:243` | **works** |
| `navigator.storage.persist()` | `:258` | correctly guarded, skipped |
| `await initOPFSStub()` | `:275` | **silent no-op** — `src/agent/fs-drivers/opfs-state.ts:230-236` returns early when `navigator.storage.getDirectory` is missing |
| `await primeSyncHandle(pathParts(PATH_MODELS_JSON))` | `:292` | **← rejects here** |

**`initOPFSStub` succeeding silently is why this was misattributed twice**: the first symptom appears
one step *after* the cause.

The worker's **import graph is fine** — a bare `new Worker("/src/agent/worker.ts", {type:"module"})`
with no host attached produced no `onerror` and emitted a real proxy message
(`{"__tauri":true,"kind":"invoke","cmd":"list_mounts",…}`). Only the OPFS calls are desktop-hostile.

### F3 — the remaining direct OPFS-DOM consumers are few ✅ VERIFIED (grep over `src/`)

`navigator.storage|createSyncAccessHandle|getDirectoryHandle|getOPFSRoot|getOpfsSessionDirHandle|FileSystemSyncAccessHandle`,
excluding `__tests__`: `src/agent/fs-drivers/opfs-state.ts`, `src/agent/fs-drivers/opfs.ts`,
`src/agent/opfs-fs-root.ts`, `src/agent/worker.ts`, `src/test-seam.ts`, `src/types/global.d.ts`,
`src/ui/DiagnosticsView.tsx`. The two raw sites in the worker are `worker.ts:782`
(`getOpfsSessionDirHandle(VIRTUAL_CWD)` + `for await` — the boot prune sweep) and `:922`
(`await navigator.storage.getDirectory()` on the `/reload` path).

### F4 — WebKitGTK ships SAB compiled but off; `JSC_useSharedArrayBuffer=1` turns it on, and worker `Atomics.wait` genuinely blocks ✅ MEASURED

`SharedArrayBuffer` is not a WebKit *feature flag* (enumerating all 486 via
`webkit_settings_get_all_features()` finds nothing) — it is a **JSC option**, settable through JSC's
`JSC_<option>` env-var convention. `strings libjavascriptcoregtk-4.1.so.0 | grep SharedArrayBuffer`
→ 14 hits including `JSC::SharedArrayBufferContents`.

Re-running the isolation probe **in the real Tauri binary** with `JSC_useSharedArrayBuffer=1`:

```json
{"coi": true, "sab": "function", "sabOk": true,
 "atomicsWaitMain": "THROW:Atomics.wait cannot be called from the current thread.",
 "worker": { "wait": "timed-out", "sab": "function" }}
```

`Atomics.wait` **blocks and times out inside a Web Worker** — exactly the primitive a sync-over-async
bridge needs. The main-thread throw is spec-correct and irrelevant (the worker is the blocking side).

### F5 — no COOP/COEP is required ✅ MEASURED

Same harness against a server with the isolation headers removed:

```json
{"coi": false, "sab": "function", "worker": {"sab": "function", "atomicsWait": "timed-out"}}
```

`crossOriginIsolated: false` **and SAB still present.** WebKitGTK does not gate SAB on cross-origin
isolation once the JSC option is on. The "can a Tauri custom protocol serve COOP/COEP?" question is
therefore **moot on Linux**. (It would matter on macOS/Windows — which do not need this driver at all,
F9.)

### F6 — `setenv()` from inside `main()` before webview creation works, so no wry or Tauri patch is needed ✅ MEASURED (in C)

The standalone C harness calls `setenv("JSC_useSharedArrayBuffer", "1", 1)` as the first statement of
`main()`, before `gtk_init` and before any webview exists. Run A (setenv) vs Run B
(`HARNESS_NO_SETENV=1`), identical otherwise:

```
RUN A: "sab":"function"    "atomicsWait":"timed-out"
RUN B: "sab":"undefined"   "atomicsWait":"THROW:Can't find variable: SharedArrayBuffer"
```

`src-tauri/src/main.rs` is six lines and its `fn main()` body is a single `pidroid_lib::run()` call,
so there is an obvious insertion point. `src-tauri/Cargo.toml:6` is `edition = "2021"`, where
`std::env::set_var` is still a **safe** call (it became `unsafe` in edition 2024) — so this is a
one-line change with no `unsafe` block today, and a note for whoever bumps the edition.

**That the Rust spelling works end-to-end in our binary is UNVERIFIED** — the mechanism was proven in
C, not in `main.rs`, because that would have meant editing a tracked file during a read-only
investigation. It is a ~10-minute experiment and it is Task 3 Step 1.

### F7 — `fs_bridge.rs` already exposes all seven `JsFsDriverSync` ops, synchronously ✅ VERIFIED

`JsFsDriverSync` (`src/agent/mount/js-driver.ts:25-35`) needs exactly seven methods. Each has a
matching **`pub fn`** (not `async fn`) in `src-tauri/src/fs_bridge.rs`:

| `JsFsDriverSync` | `fs_bridge.rs` |
|---|---|
| `readFileSync` | `fs_read_bytes` `:179` |
| `writeFileSync` | `fs_write_bytes` `:200` |
| `existsSync` | `fs_exists` `:323` |
| `statSync` | `fs_stat` `:277` |
| `readdirSync` | `fs_readdir` `:243` |
| `mkdirSync` | `fs_mkdir` `:223` |
| `unlinkSync` | `fs_remove` `:307` |

And the registry is already interface-typed: `JsDriverRegistry.registerSync(id, driver: JsFsDriverSync)`
(`src/agent/mount/js-driver-registry.ts:15-19`). **Two concrete-type seams still narrow it to OPFS**:
`src/stubs/node-fs.ts:52` types `Dispatched.driver` as `OpfsDriver`, and `src/agent/worker.ts:234`
constructs `new OpfsDriver(e.prefix)` unconditionally for every mount entry. Both are mechanical.

### F8 — the non-storage desktop arms already work ✅ VERIFIED / MEASURED

Audited by grepping `cfg(target_os = "android")|cfg(mobile)|cfg(desktop)` over `src-tauri/src` +
`src-tauri/plugins`, and `platform()|isAndroid|UNSUPPORTED_PLATFORM|"android"` over `src/`.

| area | where | desktop status |
|---|---|---|
| Foreground service | `src-tauri/src/service_lifecycle.rs`, `service_ipc.rs` | **handled** — `get_agent_service_status` returns `running:false`; `src/App.tsx:179-194` documents and takes the in-page-worker branch |
| Stronghold | `src-tauri/src/lib.rs:26-32` | **works** — every desktop run logs `[pidroid:stronghold] debug build: set encrypt work factor to 1` |
| JS-engine worker spawn | `src/agent/worker-tauri-proxy.ts` → `src/lib/worker-tauri-host.ts` | **works** — spawn is on the main thread either way |
| QuickJS WASM | `src/agent/js-engine/quickjs-engine.ts` | **works** — `exec("console.log('hi from quickjs', 40+2)")` in the real binary returned `{"stdout":"hi from quickjs 42\n"}` |
| Binary-envelope detection | `src/lib/binary-envelope.ts:41` (`/android/i.test(navigator.userAgent)`) | **correct** — measured UA is `X11; Ubuntu; Linux x86_64`, so the raw fast path is taken |
| LiteRT-LM skip | `tauri-plugin-local-llm/src/lib.rs`, `desktop.rs` | **by design** — `UNSUPPORTED_PLATFORM`, already treated as an expected skip |
| llama.cpp engine | `tauri-plugin-local-llm/src/desktop.rs` | **works** — the premise of `tests/desktop/` |
| `platform_info` / `list_mounts` | `src-tauri/src/` | **work** — both invokes returned real payloads in the binary |
| Capabilities | `src-tauri/capabilities/default.json` | already `$schema: ../gen/schemas/desktop-schema.json` |

Measured live in the binary:

```
INVOKE platform_info => {"os":"linux","version":"0.2.0","app_data_dir":"/tmp/…/.local/share/app.pidroid"}
INVOKE list_mounts   => {"version":1,"entries":[{"prefix":"/home/user/.pi/agent/sessions","driver_kind":"js","js_driver_id":"opfs-sessions",…
```

Also measured present in the page: `IndexedDB`, `localStorage`, `WebAssembly`, `Worker`,
`MessageChannel`, `isSecureContext: true`. **Only `navigator.storage` is missing.**

The two non-storage gaps are `src/ui/DiagnosticsView.tsx` (Task 4) and desktop deep-link
registration / share behaviour (`src-tauri/src/deep_link.rs:28-31,40,70`,
`src-tauri/src/share.rs:128-129` — non-Android arms exist; their desktop UX is **UNVERIFIED**, Task 6).

### F9 — Linux, macOS and Windows are three different problems ⚠️ ONE ROW MEASURED, TWO INFERRED

| | Linux (WebKitGTK) | macOS (WKWebView) | Windows (WebView2) |
|---|---|---|---|
| `navigator.storage` | ✗ measured undefined; `StorageAPIEnabled` is `"PLATFORM(COCOA)": true` in `UnifiedWebPreferences.yaml` | ✓ **UNVERIFIED** (inferred from the same line) | ✓ **UNVERIFIED** (inferred: Chromium) |
| `createSyncAccessHandle` | ✗ measured `NotSupportedError: Backend does not support this operation`; `SharedFileHandle::create` is `#if !PLATFORM(COCOA) → nullopt` in `Source/WebKit/Platform/IPC/SharedFileHandle.cpp` at every released GTK tag | ✓ **UNVERIFIED** (inferred from `SharedFileHandleCocoa.cpp`) | ✓ **UNVERIFIED** (inferred: OPFS sync handles shipped in Chrome 108) |
| SAB fallback needed? | yes — F4/F5 | no | no |

**Neither macOS nor Windows was tested.** There is no Apple or Windows machine in this environment.
The macOS inference is the stronger of the two (the `#if !PLATFORM(COCOA)` guard is explicit and the
Cocoa `create` always succeeds); the Windows one rests entirely on WebView2 being Chromium. Task 7
Step 1 is "measure, do not assume".

### F10 — upstream WebKit landed the GTK half on 2026-08-01, but it is in no release and is not sufficient alone ⚠️ PARTLY UNVERIFIED

`Source/WebKit/Platform/IPC/SharedFileHandle.cpp` on WebKit `main` now has a
`USE(UNIX_DOMAIN_SOCKETS)` implementation of `SharedFileHandle::create`, and
`Source/WTF/Scripts/Preferences/UnifiedWebPreferences.yaml` flips `FileSystemEnabled`,
`FileSystemWritableStreamEnabled` and `AccessHandleEnabled` to `true` for
`"PLATFORM(GTK) || PLATFORM(WPE)"`. Attributed by GitHub's commit list for that path to
**"[GLib] Enable file system API", ee3749d, 2026-08-01** (<https://github.com/WebKit/WebKit>).

**It is in no released tag** — checked against `webkitgtk-2.48.0`, `2.50.0`, `2.52.3`, `2.52.5`,
`2.53.1`–`2.53.4`, all of which still have the `nullopt` stub.

**And it would not be enough by itself.** `StorageAPIEnabled` was **not** flipped — still
`"PLATFORM(COCOA)": true` / `default: false` on `main` — and `Source/WebCore/page/NavigatorStorage.idl`
gates the entire `navigator.storage` attribute on it (`[EnabledBySetting=StorageAPIEnabled, SecureContext]`).
So even a trunk build would still give `navigator.storage === undefined` on GTK unless the embedder
enables the `StorageAPI` feature, which wry cannot do (`wry-0.55.1/Cargo.toml` pins
`webkit2gtk = "=2.0.2"`, and grepping `feature_enabled|FeatureList` over `webkit2gtk-2.0.2` /
`webkit2gtk-sys-2.0.2` in the cargo registry returns nothing).

**Whether `StorageAPIEnabled` gets flipped before the 2.54 branch, and when distros ship any of it,
is UNVERIFIED.** Ubuntu 24.04 LTS is on 2.52.3 today. Treat this as eventual free convergence — when
WebKitGTK catches up, the OPFS driver simply starts being selected again — **not as the plan.**

### F11 — the SAB route *deletes* the handle-priming hazard class on desktop ✅ REASONED FROM THE DESIGN DOC

[`../specs/2026-07-21-opfs-handle-priming-separation-design.md`](../specs/2026-07-21-opfs-handle-priming-separation-design.md)'s
entire invariant — "any code reading a file written in a previous session MUST call `primeSyncHandle`
first" — and its post-mortem correction (the `SessionManager.continueRecent()` → `readSessionHeader()`
silent-drop bug, `src/agent/prime-session-handles.ts`, the `[pidroid] OPFS handle-not-primed miss`
canary) exist **because OPFS sync handles must be opened asynchronously**. A driver with no handle
pool has nothing to prime: `primeSyncHandle` becomes vacuous on desktop and the whole hazard class is
structurally absent. Android keeps OPFS and keeps the invariant; the two coexist because dispatch is
already per-mount (`src/agent/mount/js-driver-registry.ts`).

**This is a reason to prefer the driver route, not a reason to relax the Android invariant.** Nothing
in Tasks 1-7 may weaken `primeSyncHandle` on the OPFS path.

### F12 — IndexedDB is not an alternative; forking upstream's sync reads is not recommended ✅ REASONED

`indexedDB` is present on desktop (measured, F8) but its API is **async-only** — there is no sync
read — so it needs the *same* SAB + `Atomics.wait` bridge as Task 3, at which point Task 3 is strictly
better (real files on disk, inspectable, Rust implementation already written, no quota, no eviction).

Removing pi-coding-agent's sync-fs dependency wholesale (`SessionManager`, `ResourceLoader`,
`ModelRuntime.create`) is large and a permanent maintenance tax against a pinned upstream, against
this repo's stated convention of wanting compile-time errors on upstream drift rather than a fork
(`AGENTS.md` § Conventions, "Type composition with upstream"). **Not recommended.** Note that this is
a separate question from F1 — F1 is *not* an upstream fork, it is a bug in our own stub.

### F13 — `waitForBoot`'s second marker goes vacuous after Task 1 ⚠️ TRAP

`tests/desktop/helpers/app.ts:109-144` documents two markers: `#root` non-empty (React mounted) and
the text not containing "Booting agent" (the Pi RPC client exists). But `src/App.tsx:749` renders
`"Booting agent…"` only when `!client`, and the client is constructed alongside the worker regardless
of whether the worker's `init()` later rejects. The measured post-Task-1 text
(`"…Sendinitialising…"`, from `src/ui/Footer.tsx:96`) contains neither marker string.

**So after Task 1 `waitForBoot` will pass against a UI whose agent worker is dead.** Task 5 must add a
third marker before anything relies on it.

---

## Global Constraints

- **Do the tasks in order, and do not skip Task 1.** It is the measured unblocker (F1), it is a
  correctness fix independent of desktop, and Tasks 2-6 are unobservable without it.
- **Never regress Android.** OPFS stays the Android driver; `primeSyncHandle` stays load-bearing there
  (F11). Any change to `src/agent/**`, `src-tauri/src/**`, `src/lib/worker-tauri-host.ts` or
  `src/agent/worker-tauri-proxy.ts` requires `npm run test:android` per `AGENTS.md` — and the emulator
  is expected to be unavailable in the CI sandbox (no KVM), so run
  `cargo check --target aarch64-linux-android` and `npm run test:android:build` and report BLOCKED for
  the emulator layer *specifically*, never for a missing toolchain.
- **Driver selection is a seam, not a fork.** Every task below routes through `JsFsDriverSync`
  (`src/agent/mount/js-driver.ts:25-35`) and `JsDriverRegistry.registerSync`. If you find yourself
  adding an `if (isDesktop)` inside `OpfsDriver`, or a second copy of `node-fs.ts`, stop.
- **No performance claim without a measurement.** Nothing here has been benchmarked. A blocking IPC
  round trip per sync `readFileSync` may be faster or slower than an OPFS sync handle; it has not been
  measured on any platform. Do not write "faster", "cheap" or "negligible overhead" into a doc, a
  comment, a commit message or a Settings string without a number and the command that produced it.
- **Do not make Task 3's SAB path the Android path.** Android has working OPFS sync handles; the SAB
  bridge exists because WebKitGTK does not. Enabling it on Android would be a rewrite of a working
  subsystem for no stated benefit.
- **`JSC_useSharedArrayBuffer` is a Linux/WebKitGTK-only knob.** Setting it must be conditional
  (`#[cfg(target_os = "linux")]` or equivalent) and must not appear in the Android build.
- **Ephemeral is a declared state, not a silent one.** After Task 2 sessions do not survive a restart.
  The UI must say so (Task 2 Step 5); shipping a build that silently drops a user's chat history is
  worse than not shipping desktop at all.
- **Do not weaken `waitForBoot` to make a suite go green** (F13). Strengthen it.
- **macOS and Windows are UNVERIFIED until someone runs them** (F9). No task may assume they work; no
  doc may claim they do. Task 7 measures.

---

## File Structure

**Created:**
- `tests/opfs-stub-enoent.test.ts` — Task 1's unit guard
- `src/agent/fs-drivers/memory.ts` — in-memory `JsFsDriverSync` (Task 2)
- `src/agent/fs-drivers/memory.__tests__.ts` or `tests/fs-driver-memory.test.ts` — per repo convention
- `src/agent/fs-drivers/sab-protocol.ts` — SAB request/response wire format, shared by both sides (Task 3)
- `src/agent/fs-drivers/sab-sync.ts` — worker-side `JsFsDriverSync` speaking that protocol (Task 3)
- `src/lib/sab-fs-host.ts` — main-thread responder (Task 3)
- `tests/desktop/ui-boot.spec.ts` — the React-UI desktop spec (Task 5)
- `tests/desktop/agent-worker.spec.ts` — the worker desktop spec (Task 5)
- `docs/architecture/desktop.md` — the desktop story in one place (Task 6)

**Modified:**
- `src/agent/opfs-fs-root.ts` — ENOENT-shaped stub errors (Task 1)
- `src/stubs/node-fs.ts` — `Dispatched.driver` widened from `OpfsDriver` to `JsFsDriverSync` (`:52`, Task 2)
- `src/agent/worker.ts` — driver *selection* instead of `new OpfsDriver(e.prefix)` (`:234`); the two raw OPFS-DOM sites (`:782`, `:922`) seamed (Task 2)
- `src/agent/fs-drivers/opfs-state.ts` — `initOPFSStub`'s silent no-op made explicit (Task 2)
- `src-tauri/src/main.rs` — `JSC_useSharedArrayBuffer` on Linux (Task 3)
- `src/lib/worker-tauri-host.ts`, `src/agent/worker-tauri-proxy.ts` — SAB channel attachment (Task 3)
- `src/ui/DiagnosticsView.tsx` — driver-aware storage probes (Task 4)
- `tests/desktop/helpers/app.ts` — a real third boot marker (Task 5, F13)
- `tests/desktop/README.md` — what the suite covers once it covers the UI and worker (Task 5)
- `src-tauri/tauri.conf.json` — window sizing / menu (Task 6)
- `AGENTS.md` — the `tauri dev` and `test:desktop` bullets, as each layer stops being true (Tasks 1, 2, 5)
- `docs/dev/test-infrastructure.md` — the desktop lane in the layer policy (Task 5)

---

### Task 1: Make the unavailable-backend error look like a missing file

**Small.** The measured unblocker (F1). Independent of everything else in this plan: it is a
correctness fix in our own stub, and it is what makes the desktop UI render.

**Files:**
- Modify: `src/agent/opfs-fs-root.ts` (`:133-138`, and the inline throw at `:181`)
- Create: `tests/opfs-stub-enoent.test.ts`

**Interfaces:**
- Consumes: nothing
- Produces: every stub rejection/throw from the non-OPFS branch carries `code: "ENOENT"` alongside the
  existing `NOT_AVAILABLE_MSG` message

- [ ] **Step 1: Write the failing test first**

`tests/opfs-stub-enoent.test.ts`, node env (the default suite), where `isOpfsEnv` is already false:

- `readFileSync` on any path throws an error with `err.code === "ENOENT"` **and** the message still
  containing `NOT_AVAILABLE_MSG` (both matter — the code is what upstream branches on, the message is
  what a human debugs with).
- the async stub rejects with the same shape.
- `existsSync` still returns `false` and does **not** throw — this is existing behaviour
  (`src/agent/opfs-fs-root.ts:8-11`) and the test pins it so a future refactor cannot make it throw.

- [ ] **Step 2: Add one error factory and route both stubs through it**

Something equivalent to:

```ts
function notAvailableError(): NodeJS.ErrnoException {
  return Object.assign(new Error(NOT_AVAILABLE_MSG), { code: "ENOENT" });
}
```

used by `_stubAsync` (`:133`), `_stubSync` (`:137`) and the inline
`(() => { throw new Error(NOT_AVAILABLE_MSG); })` at `:181`. **One factory, three call sites** — a
partial conversion is the failure mode here, because whichever site is missed is the one upstream will
hit.

Document the semantics in a comment: *a backend that cannot serve any file reports every file as
missing; `existsSync` already says exactly that.*

- [ ] **Step 3: Verify — unit**

Run: `npm test && npm run build`
Expected: PASS, with the new test green and no other test moving.

- [ ] **Step 4: Verify — the actual claim, in the real binary**

This is the step that proves the task. Build and drive the desktop binary:

```bash
npm run test:desktop:build
xvfb-run -a npx vitest run --config vitest.desktop.config.ts
```

Then, with a throwaway spec using `startApp({ waitForBoot: false })` and
`tests/desktop/helpers/app.ts`'s `execute`, assert `document.getElementById("root").textContent` is
non-empty and that no `window` `error` event fired. Expected content shape, from the F1 measurement:
`"ChatSessionsSettingsDiagnostics(untitled)Sendinitialising…"`.

**`initialising…` is expected and correct at this stage** — it is `src/ui/Footer.tsx:96`, and the
agent worker is still dead (F2). Do not chase it here.

- [ ] **Step 5: Android regression check**

`src/agent/**` changed, so per `AGENTS.md` this needs Android verification:

```bash
source scripts/android-env.sh && cargo check --target aarch64-linux-android
npm run test:android    # or at minimum tests/android/session-resume.spec.ts
```

`tests/android/session-resume.spec.ts` asserts the `[pidroid] OPFS handle-not-primed miss` canary
never appears; on Android `isOpfsEnv` is true so none of these stubs run at all, and that spec is the
proof. Report BLOCKED for the emulator layer only if there is genuinely no KVM.

- [ ] **Step 6: Correct the docs that this task falsifies**

`AGENTS.md`'s `npm run tauri dev` bullet and `tests/desktop/README.md`'s "Known limitation" section
already carry the layered version of this story. Update them to say the first layer is **fixed**, not
merely fixable, and leave layers 2 and 3 standing.

- [ ] **Step 7: Commit**

```bash
git add src/agent/opfs-fs-root.ts tests/ AGENTS.md tests/desktop/README.md
git commit -m "fix(opfs): report an unavailable backend as ENOENT"
```

---

### Task 2: An in-memory sync driver, and driver *selection*

**Small–Medium.** The meaningful intermediate state: **a usable desktop app with a live agent and
ephemeral sessions.** Good enough for development, demos and a desktop test lane; not good enough to
ship to a user without saying so.

**Files:**
- Create: `src/agent/fs-drivers/memory.ts`, plus its unit test
- Modify: `src/stubs/node-fs.ts` (`:52`)
- Modify: `src/agent/worker.ts` (`:234`, `:782`, `:922`)
- Modify: `src/agent/fs-drivers/opfs-state.ts` (`:230-236`)

**Interfaces:**
- Consumes: `JsFsDriverSync` (`src/agent/mount/js-driver.ts:25-35`), `JsDriverRegistry.registerSync` (`src/agent/mount/js-driver-registry.ts:15`)
- Produces: `class MemoryFsDriver implements JsFsDriverSync`; a `selectSyncDriver(prefix)` seam in `worker.ts` that returns `OpfsDriver` when OPFS is available and `MemoryFsDriver` otherwise

- [ ] **Step 1: Write the driver's tests first**

The seven methods over an in-memory tree, in node env. Cover the semantics `OpfsDriver` already
provides, because pi-coding-agent depends on them: `statSync` on a directory vs a file, `readdirSync`
`DirEntry` shape, `mkdirSync` recursive behaviour, `unlinkSync` on a missing path, and
`readFileSync` on a missing path throwing **`code: "ENOENT"`** (Task 1's shape — this is the same
contract, now for a driver that is genuinely present but empty).

**Derive the expected semantics from `src/agent/fs-drivers/opfs.ts`, not from Node's `fs` docs.** The
two drivers must be interchangeable behind the dispatcher; where OPFS deviates from Node, the memory
driver deviates identically or the tests are wrong.

- [ ] **Step 2: Widen the two concrete-type seams**

`src/stubs/node-fs.ts:52` — `driver: OpfsDriver` → `driver: JsFsDriverSync`. Expect the compiler to
find every place that relied on an `OpfsDriver`-only member; each one is either a genuine interface
gap (add it to `JsFsDriverSync`, deliberately) or an accident (fix the call site). **Do not widen by
casting.**

`src/agent/worker.ts:234` — `const sync = new OpfsDriver(e.prefix)` → a selection function. Selection
is by **capability, not by platform string**: `typeof navigator?.storage?.getDirectory === "function"`,
the same predicate `src/agent/opfs-fs-root.ts:8-11` and
`src/agent/fs-drivers/opfs-state.ts:230-236` already use. A build that gains OPFS later (F10) then
starts selecting it with no code change.

- [ ] **Step 3: Make `initOPFSStub`'s no-op audible**

`src/agent/fs-drivers/opfs-state.ts:230-236` returns early and silently when OPFS is absent, which is
why F2's failure surfaced a step after its cause. Log once, at boot, which sync driver was selected
and why. **This is the one line that would have saved two misattributions** — keep it terse and keep
it unconditional.

- [ ] **Step 4: Seam the two raw OPFS-DOM sites in the worker**

`worker.ts:782` (boot prune sweep, `getOpfsSessionDirHandle` + `for await`) and `worker.ts:922`
(`/reload`, raw `await navigator.storage.getDirectory()`). Both need a driver-agnostic path — for the
memory driver, the sweep is a `readdirSync` over the sessions prefix, or a documented no-op if there
is nothing persistent to prune. **A no-op is acceptable here and a silent one is not**; say so in a
comment.

- [ ] **Step 5: Say "ephemeral" in the UI**

A build where sessions vanish on restart must tell the user. The Diagnostics panel is the natural
place and Task 4 rewrites it anyway — but do not defer the *statement* to Task 4; a one-line surface
now is the point. Coordinate the wording so Task 4 does not duplicate it.

- [ ] **Step 6: Verify — unit and E2E**

```bash
npm test
npm run build
npx playwright test tests/e2e/
```

Expected: PASS. Playwright runs in Chromium, where OPFS is present, so `tests/e2e/` must select the
**OPFS** driver and be completely unmoved by this task. **If a Playwright spec changes behaviour, the
selection predicate is wrong** — that is the signal, do not paper over it.

- [ ] **Step 7: Verify — the actual claim, in the real binary**

The agent worker reaches ready on Linux desktop. `window.__pidroidPerfTimings.workerReady` is
non-null (it was `null` in F2), and a chat turn completes end to end. `PIDROID_MOCK_LLM=1` keeps this
from needing a real provider; note that `tests/desktop/global-setup.ts` deliberately spawns Vite
*without* it, so a spec that wants the mock needs its own setup — decide which, and write it down.

- [ ] **Step 8: Android regression check**

Same as Task 1 Step 5. `src/agent/**` changed and this one touches the **driver construction path**,
so `tests/android/session-resume.spec.ts` is the one that matters most: Android must still select
`OpfsDriver`, still prime handles, and still never print the not-primed canary.

- [ ] **Step 9: Commit**

```bash
git add src/agent/ src/stubs/node-fs.ts tests/
git commit -m "feat(desktop): in-memory sync fs driver and capability-based driver selection"
```

---

### Task 3: A SharedArrayBuffer + `Atomics.wait` bridge to `fs_bridge`

**Medium.** Turns Task 2's ephemeral agent into a durable one. The risky unknowns (SAB availability,
`Atomics.wait` actually blocking, COOP/COEP, whether a wry patch is needed) were retired
experimentally — F4, F5, F6 — and the Rust side already exists (F7). What is left is protocol work.

**Files:**
- Create: `src/agent/fs-drivers/sab-protocol.ts`, `src/agent/fs-drivers/sab-sync.ts`, `src/lib/sab-fs-host.ts`, plus unit tests
- Modify: `src-tauri/src/main.rs`
- Modify: `src/lib/worker-tauri-host.ts`, `src/agent/worker-tauri-proxy.ts`
- Modify: `src/agent/worker.ts` (selection gains a third arm)

**Interfaces:**
- Consumes: `fs_bridge.rs`'s seven `pub fn` commands (F7); the existing worker↔main proxy channel
- Produces: `class SabFsDriver implements JsFsDriverSync`; a `SharedArrayBuffer` control/data pair attached before `new PiRpcClient(worker)`

- [ ] **Step 1: Prove F6's Rust spelling before building anything on it — this is a gate**

Add the `setenv` equivalent to `src-tauri/src/main.rs` (first statement of `fn main()`, before
`pidroid_lib::run()`), Linux-only, then measure in the real binary that a Web Worker sees
`typeof SharedArrayBuffer === "function"` and that `Atomics.wait` returns `"timed-out"` rather than
throwing.

`src-tauri/Cargo.toml:6` is `edition = "2021"`, so `std::env::set_var` is safe today (F6). Leave a
comment saying it becomes `unsafe` under edition 2024 and why calling it before any thread spawns is
the sanctioned pattern.

**If this fails, stop.** The rest of the task is unbuildable and Task 2's in-memory driver remains the
desktop story. Record the failure and what was tried.

- [ ] **Step 2: Design the wire protocol, and test it without a browser**

`sab-protocol.ts` holds the encode/decode with **no DOM and no Tauri dependency**, so it is unit
testable in the default node suite. It must specify, explicitly:

- request framing: op code, path, args; response framing: status, payload length, payload.
- **error transport.** A failed `fs_read_bytes` must arrive as a throw on the worker side carrying
  `code: "ENOENT"` where appropriate — the same contract as Task 1 and Task 2. An error that arrives
  as an empty buffer is a silent-corruption bug.
- **sizing and chunking.** A file larger than the data buffer must be a defined multi-round-trip case,
  not an overflow. Pick the buffer size deliberately and write down the reasoning.
- **the wake protocol.** `Atomics.store` then `Atomics.notify`, with a generation/sequence counter so
  a late response from an abandoned request cannot be mistaken for the current one.
- **timeout.** `Atomics.wait` with an infinite timeout deadlocks the worker permanently if the main
  thread dies. Use a finite one and define what the driver does when it expires.

- [ ] **Step 3: Implement both ends**

Worker side (`sab-sync.ts`): `postMessage` the request, `Atomics.wait(ctl, 0, 0)`, read the response
out of the SAB. Main-thread side (`sab-fs-host.ts`): receive, `await invoke(...)` the `fs_bridge`
command, write the result into the SAB, `Atomics.store` + `Atomics.notify`.

**The main thread must be free while the worker blocks** — that is the whole mechanism. Do not route
this through anything that can be re-entered from the blocked worker.

Attachment ordering follows the existing rule in `AGENTS.md`: the host must be attached **before**
`new PiRpcClient(worker)` in `src/App.tsx`, exactly as `attachWorkerTauriHost` is.

- [ ] **Step 4: Wire it into selection**

The predicate from Task 2 Step 2 gains a third arm: OPFS if available, else SAB-backed if
`SharedArrayBuffer` is present **and** the host is attached, else in-memory. Keep the in-memory arm —
it is the fallback that keeps the app usable when the SAB path is unavailable, and it is what the unit
tests exercise.

- [ ] **Step 5: State the priming consequence in the code, not only here**

`primeSyncHandle` is vacuous for this driver (F11). Put a comment at the selection site pointing at
[`../specs/2026-07-21-opfs-handle-priming-separation-design.md`](../specs/2026-07-21-opfs-handle-priming-separation-design.md)
saying the invariant is **OPFS-specific and still binding there**. The risk this guards against is a
future reader concluding priming is obsolete everywhere.

- [ ] **Step 6: Verify**

```bash
npm test
npm run build
npx playwright test tests/e2e/
cd src-tauri && cargo test
npm run test:desktop
```

Plus, in the real binary: sessions survive an app restart. Create a session, kill the app, relaunch,
and assert the session is listed and its content readable — **the restart is the test**, an in-process
write-then-read proves nothing about durability.

- [ ] **Step 7: Android regression check**

`src/agent/**`, `src-tauri/src/**`, `src/lib/worker-tauri-host.ts` and
`src/agent/worker-tauri-proxy.ts` all changed — this is the highest-risk task in the plan for Android.

```bash
source scripts/android-env.sh && cargo check --target aarch64-linux-android
npm run test:android:build
npm run test:android
```

Android must still take the OPFS arm and must never construct a SAB driver. Assert that, do not assume
it.

- [ ] **Step 8: Commit**

```bash
git add src/ src-tauri/ tests/
git commit -m "feat(desktop): synchronous fs over SharedArrayBuffer and fs_bridge"
```

---

### Task 4: Make Diagnostics driver-aware

**Small.** `src/ui/DiagnosticsView.tsx` currently equates "storage works" with "OPFS works" — it
probes `navigator.storage.getDirectory` at `:15-16` and `:25`, and runs main-WebView OPFS self-tests at
`:165-190`. On desktop every one of those reports `fail`, which is *literally* true and *practically*
misleading once Task 2 or Task 3 has given the agent a working storage backend.

**Files:**
- Modify: `src/ui/DiagnosticsView.tsx`
- Modify: whichever E2E spec covers the Diagnostics tab (find it; do not assume it exists)

**Interfaces:**
- Consumes: the selected-driver identity from Task 2's selection seam
- Produces: probes phrased as "the agent's storage backend is X, and here is its self-test", with the OPFS-specific probes shown only when OPFS is the selected backend

- [ ] **Step 1: Report the backend, then test *that* backend**

Replace "does `navigator.storage` exist" with "which sync driver did the worker select, and does a
write→read→delete round trip through it succeed". The existing comment at `:158-164` already warns
that a main-WebView OPFS pass "does NOT guarantee the agent's OPFS is healthy" — this task is that
warning taken seriously.

- [ ] **Step 2: Keep the OPFS probes, conditionally**

They are the Android diagnostic and they are load-bearing there. Show them when OPFS is selected;
otherwise show the selected backend's own probes. **Do not delete them.**

- [ ] **Step 3: Say what "ephemeral" means, where the user will look**

If the in-memory driver is selected, the panel says so in plain words: sessions do not survive a
restart. This is the permanent home for Task 2 Step 5's statement.

- [ ] **Step 4: Verify**

```bash
npm test
npm run build
npx playwright test tests/e2e/
```

Playwright is a user-visible UI change, so per `docs/dev/test-infrastructure.md` layer 2 it is
required, not optional. Then confirm in the real desktop binary that the panel reports the desktop
backend as healthy rather than `fail`.

- [ ] **Step 5: Commit**

```bash
git add src/ui/DiagnosticsView.tsx tests/
git commit -m "fix(diagnostics): report the selected storage backend, not OPFS"
```

---

### Task 5: A desktop test lane

**Medium.** `tests/desktop/` already exists, already builds and drives the **real Tauri binary** under
WebDriver, and already puts the real llama.cpp engine behind real Tauri IPC
(`tests/desktop/README.md`, `package.json`'s `test:desktop*` scripts). What it cannot do today is
drive the React UI or the agent worker. Tasks 1 and 2 remove that limit; this task takes the ground.

**Most of the cost is porting `tests/e2e/` journeys, not new infrastructure.**

**Files:**
- Modify: `tests/desktop/helpers/app.ts` (a real third boot marker — F13)
- Create: `tests/desktop/ui-boot.spec.ts`, `tests/desktop/agent-worker.spec.ts`
- Modify: `tests/desktop/README.md`, `docs/dev/test-infrastructure.md`, `AGENTS.md`

**Interfaces:**
- Consumes: `startApp`/`waitForBoot`/`execute` from `tests/desktop/helpers/app.ts`; the real binary from `npm run test:desktop:build`
- Produces: a desktop lane that covers UI + worker + IPC + engine on one platform without a device

- [ ] **Step 1: Fix `waitForBoot` before writing anything that depends on it (F13)**

Its two markers (`#root` non-empty; text lacks "Booting agent") are both satisfied by a UI whose
worker is dead, because `src/App.tsx:749` shows "Booting agent…" only when `!client` and the client
exists regardless. Add a marker that means *the worker actually came up* —
`window.__pidroidPerfTimings.workerReady` being non-null is the obvious candidate and is already what
F2 used to diagnose the failure.

**Write the negative test:** with the worker deliberately broken, `waitForBoot` must fail. A boot
marker that cannot go red is not a marker.

- [ ] **Step 2: `ui-boot.spec.ts`**

React mounts; all four tabs render; no uncaught `window` error during boot. This is Task 1's
acceptance criterion, promoted from a throwaway spec into the suite.

- [ ] **Step 3: `agent-worker.spec.ts`**

The worker reaches ready; a chat turn completes; and — after Task 3 — a session survives an app
restart. Keep the restart case in its own spec or clearly separated: `tests/desktop/README.md` records
that the suite deliberately shares **one app and one loaded model** across specs, and a restart
violates that. Do not break the sharing contract silently.

- [ ] **Step 4: Decide the mock-LLM story and write it down**

`tests/desktop/global-setup.ts` deliberately spawns Vite **without** `PIDROID_MOCK_LLM` and without
`PIDROID_E2E` (real engine, real shipping catalog — `tests/desktop/README.md`). A UI/worker spec
generally wants the mock. Either add a second Vite instance, or gate per-spec, or accept the real
engine — pick one, justify it in the README, and do not leave the two suites silently sharing a
setup that suits only one of them.

- [ ] **Step 5: Put the lane in the layer policy**

`docs/dev/test-infrastructure.md` states a three-layer policy (unit / Playwright / Android) plus
journey tests. Desktop is now a real fourth surface with a distinct property: **real Tauri IPC without
a device.** Say what it is for, what it does *not* substitute for (it is not Android — no WebView CSP,
no Android fs semantics, no foreground service), and when a task needs it.

Update `AGENTS.md`'s `npm run test:desktop` bullet to match what the suite now covers.

- [ ] **Step 6: Verify**

```bash
npm run test:desktop
npm test && npm run build
```

Expected: the existing `tests/desktop/local-llm-llama.spec.ts` still passes unchanged alongside the new
specs.

- [ ] **Step 7: Commit**

```bash
git add tests/ docs/ AGENTS.md
git commit -m "test(desktop): drive the React UI and the agent worker"
```

---

### Task 6: Desktop UX

**Medium.** Product work, not engineering risk — but it is what separates "the app runs on a desktop"
from "the app is a desktop app". Do not start it before Task 2; there is nothing to shape until the
agent runs.

**Files:**
- Modify: `src-tauri/tauri.conf.json` (`app.windows[0]` is `{title: "PiDroid", width: 800, height: 600}` today)
- Modify: UI layout under `src/ui/` as the design requires
- Modify: `src-tauri/src/share.rs`, `src-tauri/src/deep_link.rs` if their desktop arms need behaviour rather than stubs
- Create: `docs/architecture/desktop.md`

**Interfaces:**
- Consumes: a working desktop agent (Tasks 1-3)
- Produces: a desktop-shaped window, keyboard affordances, and a documented desktop story

- [ ] **Step 1: Brainstorm before building**

This is a design task with real product choices in it (menu bar or not; how a phone-shaped chat column
behaves at 1600 px; whether share becomes "reveal in file manager"). Per the repo's own guidance, use
superpowers:brainstorming here rather than picking defaults silently.

- [ ] **Step 2: Window and layout**

Sizing/min-size in `tauri.conf.json`; a layout that does not stretch a phone column across a wide
monitor. Playwright covers this (layer 2) — write the specs at the widths you claim to support.

- [ ] **Step 3: Keyboard**

Desktop users expect at minimum: submit, newline, cancel a running turn, tab switching. Audit what
exists before adding; some of it may already work.

- [ ] **Step 4: Share and deep links**

`src-tauri/src/share.rs:128-129` has a non-Android `share_file_impl` stub, and
`src-tauri/src/deep_link.rs:28-31,40,70` has a non-Android arm via `tauri-plugin-deep-link`. **Whether
desktop deep-link registration actually works is UNVERIFIED** — nobody has tried it. Verify before
designing on top of it; the check is to register the scheme and open a link from outside the app.

- [ ] **Step 5: Document**

`docs/architecture/desktop.md`: which storage driver is selected where and why, what is Android-only
and what merely looks it, and the current UNVERIFIED list. Link it from `AGENTS.md`'s reference table.

- [ ] **Step 6: Verify**

```bash
npm test && npm run build
npx playwright test tests/e2e/
npm run test:desktop
```

- [ ] **Step 7: Commit**

```bash
git add src/ src-tauri/ docs/ tests/ AGENTS.md
git commit -m "feat(desktop): desktop-shaped window, keyboard and docs"
```

---

### Task 7: macOS and Windows bring-up

**Medium–Large, genuinely unknown.** Everything about this task is **UNVERIFIED** (F9). It is last
because it cannot be estimated, not because it is least valuable — if the inference in F9 holds, these
two platforms need **none** of Tasks 2, 3 or 4's storage work, which would make them the cheapest
desktop targets and this task the most valuable one in the plan. That is exactly why it must be
measured rather than assumed.

**Files:** unknown until Step 1 runs. Expect
`src-tauri/plugins/tauri-plugin-local-llm/` (vendored llama.cpp via CMake), CI workflow files, and
possibly nothing else.

**Interfaces:**
- Consumes: Task 1 (needed everywhere) and Task 5's lane as the template
- Produces: a measured answer to "does PiDroid run on macOS / Windows", and whatever the answer requires

- [ ] **Step 1: Measure the two inferences, before anything else**

On a real Mac and a real Windows machine, with a build from Task 1:

- Is `navigator.storage` defined? Does `createSyncAccessHandle()` return a working handle **in a
  worker**? (`createSyncAccessHandle` is `Exposed=Worker` only — a main-thread `TypeError` is spec, not
  a bug, and misreading it as a failure is an easy way to get the wrong answer.)
- Does the agent worker reach ready with the **OPFS** driver, i.e. with no Task 2/3 code involved?

**F9's macOS and Windows columns are inference from `#if !PLATFORM(COCOA)` and from WebView2 being
Chromium. Neither has been run.** If they hold, both platforms skip Tasks 2-4 entirely.

- [ ] **Step 2: Measure the build, which is the actual risk**

`tauri-plugin-local-llm` vendors llama.cpp and builds it through CMake on every
`cargo build`/`cargo check` for the target. **Only its Android and Linux paths have ever been
exercised in this repo — whether the vendored CMake builds for macOS or Windows is UNVERIFIED**, and
it is the main risk in an otherwise cheap-looking route. Verify by running
`cargo build -p tauri-plugin-local-llm` on each host and recording the exact failure if any.

Note the adjacent hazard documented in `AGENTS.md`: a cdylib can link with dangling `common_chat_*`
symbols and report success, failing only at `dlopen`. `scripts/check-llama-shim-symbols.sh` is the
Android guard; whether an equivalent is needed on macOS/Windows depends on Step 2's outcome — decide
explicitly rather than inheriting the Android answer.

- [ ] **Step 3: Only now, plan the work**

Write the findings into a decision doc under `docs/superpowers/decisions/` **before** writing code. If
Step 1 confirms F9, the remaining work is Task 6's UX plus CI; if it refutes F9, these platforms join
the Linux storage track and this task is re-scoped.

- [ ] **Step 4: Verify**

The full suite on each platform, plus `npm run test:desktop` if the harness ports (it currently
depends on `WebKitWebDriver`, `tauri-driver` and `xvfb-run` — the driver layer is Linux-specific and
**whether an equivalent exists for the other two ports is UNVERIFIED**).

- [ ] **Step 5: Commit**

```bash
git add docs/superpowers/decisions/
git commit -m "docs(desktop): macOS and Windows bring-up findings"
```

---

## What this plan does not claim

- **No performance number, anywhere.** Nothing in this plan has been benchmarked. The SAB bridge makes
  every sync fs call a blocking round trip through the main thread; whether that is faster or slower
  than an OPFS sync handle has **not been measured on any platform**, and the in-memory driver's
  behaviour under a large session history has not been measured either.
- **That the Rust spelling of F6 works.** `setenv()` from `main()` was proven in a C harness
  (F6), not in `src-tauri/src/main.rs`. **UNVERIFIED** — Task 3 Step 1.
- **That macOS or Windows works as-is.** F9's two right-hand columns are inference from WebKit's
  `#if !PLATFORM(COCOA)` guard and from WebView2 being Chromium. **Neither platform was run.** Task 7
  Step 1 is the measurement.
- **That the vendored llama.cpp CMake builds for macOS or Windows.** Only Android and Linux have ever
  been exercised. **UNVERIFIED** — Task 7 Step 2, and the largest single unknown in the plan.
- **That desktop deep-link registration works.** A non-Android arm exists
  (`src-tauri/src/deep_link.rs:28-31,40,70`); it has never been exercised. **UNVERIFIED** — Task 6
  Step 4.
- **That WebKitGTK will ship the fix in any particular release.** The GTK `SharedFileHandle` commit
  landed on trunk 2026-08-01 and is in no tag; `StorageAPIEnabled` is still Cocoa-only on trunk, so
  even a trunk build would leave `navigator.storage` undefined on GTK. Release timing and whether
  `StorageAPIEnabled` gets flipped are both **UNVERIFIED** (F10). Nothing in this plan may depend on
  it.
- **That the SAB protocol's sizing is right.** No file-size distribution has been measured for real
  sessions; Task 3 Step 2 picks a buffer size and must record its reasoning as a choice, not a fact.
- **Anything about Android behaviour changing.** Android keeps OPFS, keeps `primeSyncHandle`, and
  keeps the not-primed canary. Every task that touches shared code carries an Android regression step
  for exactly that reason.
