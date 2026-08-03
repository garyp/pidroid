# Desktop end-to-end suite

Drives the **real Tauri desktop binary** through WebDriver against the **real
llama.cpp engine**. Run it with:

```bash
npm run test:desktop           # builds, then runs under xvfb-run
```

or, if you already have a binary and a display:

```bash
npm run test:desktop:build     # cargo build --bin pidroid (debug)
xvfb-run -a npm run test:desktop:run
```

Prerequisites (Linux):

| what | why | install |
|---|---|---|
| `WebKitWebDriver` | the native WebDriver for WebKitGTK | `apt install webkit2gtk-driver` |
| `tauri-driver` | proxies `tauri:options` → `webkitgtk:browserOptions` | `cargo install tauri-driver --locked` |
| `xvfb-run` | the app opens a real GTK window | `apt install xvfb` |
| a GGUF | the model under test | downloaded on first run into `~/.cache/pidroid-test-models` (~550 MB), or pre-place it there |

The suite is **not** part of `npm test` or `npm run test:e2e`: it needs a
built binary, a display, and half a gigabyte of model on disk.

## Why this exists

The llama.cpp coverage matrix had a hole exactly where it mattered:

| layer | engine | Tauri IPC | runs without a device |
|---|---|---|---|
| `cargo test -p tauri-plugin-local-llm` | real | — | yes |
| Playwright (`tests/e2e/`) | — | mocked | yes |
| Android emulator (`tests/android/`) | real | real | **no** |

Nothing that ran off-device put a real engine behind a real Tauri IPC bridge.
This suite does, and it is only possible because
`src-tauri/plugins/tauri-plugin-local-llm/src/desktop.rs` builds a real
`LlamaCppEngine` on desktop (`Runtime::LitertLm` returns
`UNSUPPORTED_PLATFORM` there — LiteRT-LM is Kotlin, Android-only). llama.cpp
is therefore the first local-LLM engine testable without an emulator.

## How it is wired

* `global-setup.ts` spawns a real Vite dev server on 1420. A **debug**
  `cargo build` produces a *dev-mode* Tauri binary (the `custom-protocol`
  feature that embeds `frontendDist` is a release-build concern), so it loads
  `tauri.conf.json`'s `build.devUrl`. Same shape as
  `tests/android/global-setup.ts`. Deliberately spawned **without**
  `PIDROID_MOCK_LLM` and without `PIDROID_E2E`: real engine, real shipping
  catalog.
* `helpers/app.ts` spawns `tauri-driver`, opens a WebDriver session with
  `tauri:options.application` pointing at `src-tauri/target/debug/pidroid`,
  and gives each run a **fresh `HOME`/`XDG_*`** so both Tauri's
  `app_data_dir()` (hence the downloads root) and WebKitGTK's own storage are
  per-run.
* `helpers/webdriver.ts` is a ~200-line W3C WebDriver client over `fetch`.
  Hand-rolled on purpose: the suite needs six endpoints, and WebdriverIO
  would add ~90 transitive packages plus its own runner. **The suite adds zero
  npm dependencies.**
* `helpers/model-fixture.ts` verifies the GGUF against the *shipping
  catalog's own pinned sha256*, then hard-links it into the app's own
  downloads root at the path the app's own `modelRelativePath()` computes.

**One app, one loaded model, four specs.** The engine holds one model at a
time and a load costs ~2 s, so the specs share it rather than reloading four
times. They are still individually runnable — `ensureModelLoaded()` in the
spec is a single `status` round trip when the model is already loaded, and a
real load when you run one spec with `-t`. A spec that unloads or swaps the
model must call it from every spec after it.

Two WebKitGTK-specific traps the harness handles, both of which cost real
debugging time:

* **`no such frame`.** WebKitWebDriver hands out a session while the app is
  still on `about:blank`; once wry navigates, every script call fails with
  `no such frame` and *keeps* failing. `switchToTopFrame()` (POST `/frame`
  with `id: null`) is what unsticks it.
* **Cold-Vite boot race.** The window opens while Vite is still pre-bundling
  deps; a module that 504s aborts instantiation of the whole graph with no
  visible error. `waitForBoot` reloads on stall.

## Known limitation: the UI and agent worker do not run on WebKitGTK *today*

This suite drives **page context → real Tauri IPC → real engine**. It does
*not* drive the React UI or the agent worker.

That is a limitation of the current tree, not one immovable upstream wall.
**The blocker is three stacked layers, and only the third is WebKit's.** An
earlier version of this section attributed all of it to WebKitGTK's missing
OPFS support; that was substantially wrong about the first and most important
layer, and a reader acting on it would have concluded the whole thing was
out of our hands. It is not. Full investigation, with every measurement's
command and output:
[`../../.superpowers/sdd/desktop-support-scoping.md`](../../.superpowers/sdd/desktop-support-scoping.md);
staged plan:
[`../../docs/superpowers/plans/2026-08-02-desktop-support.md`](../../docs/superpowers/plans/2026-08-02-desktop-support.md).

### Layer 1 — ours, and roughly five lines

`navigator.storage` is `undefined` in the app's page — with and without
`TAURI_WEBVIEW_AUTOMATION`, and in a secure context
(`window.isSecureContext === true`). So `src/agent/opfs-fs-root.ts:8-11`'s
`isOpfsEnv` is false and the stub branch is selected. **The crash is what that
branch throws**, `src/agent/opfs-fs-root.ts:133-138`:

```ts
function _stubAsync(): Promise<never> { return Promise.reject(new Error(NOT_AVAILABLE_MSG)); }
function _stubSync(): never { throw new Error(NOT_AVAILABLE_MSG); }
```

A bare `Error` with **no `.code`**. pi-coding-agent's `config.js:381-389` reads
its own `package.json` at module scope inside
`catch (e) { if (err.code !== "ENOENT") throw e; }`, so a code-less error is
rethrown out of module evaluation and takes `main.tsx`'s whole import graph
down with it (reached via `ChatView` → `slash-command-router` →
`agent/prompt-args` → upstream `prompt-templates` → `config.js`). React never
mounts; `#root` stays empty forever.

**Measured:** patching *only* that upstream `catch` in gitignored `node_modules`
and re-running the identical probe against the real binary produced

```
FINAL={"errs":[],"text":"ChatSessionsSettingsDiagnostics(untitled)Sendinitialising…","len":1635}
```

— i.e. **the React UI renders on Linux desktop**: tab bar, chat pane, send
button, footer, zero console errors. The patch was reverted. The production fix
is an ENOENT-shaped error in *our own stub*, which is also the semantically
correct behaviour: a backend that cannot serve any file should report every
file as missing, exactly as `existsSync` already does on that branch.

### Layer 2 — ours, and a driver's worth of work

With the UI up, the agent worker's `init()` still rejects, at
`src/agent/worker.ts:292` — the first `primeSyncHandle`. pi-coding-agent needs
**synchronous** file reads, and OPFS sync access handles are the only sync
backend this repo has.

Note the ordering trap: `await initOPFSStub()` at `src/agent/worker.ts:275`
**silently no-ops** when `navigator.storage.getDirectory` is missing
(`src/agent/fs-drivers/opfs-state.ts:230-236`), so the first symptom appears one
step *after* the cause. That is why this was misattributed twice.

The worker's import graph itself is fine — a bare
`new Worker("/src/agent/worker.ts", {type:"module"})` with no host attached
raised no `onerror` and emitted a real `list_mounts` proxy message. Only the
OPFS calls are desktop-hostile, and the full set of direct OPFS-DOM consumers
under `src/` is seven files.

This layer is solved by a non-OPFS `JsFsDriverSync` — in-memory first
(ephemeral sessions, usable app), then Rust-backed. Note that
`src-tauri/src/fs_bridge.rs` already exposes all seven ops `JsFsDriverSync`
needs (`fs_read_bytes` `:179`, `fs_write_bytes` `:200`, `fs_mkdir` `:223`,
`fs_readdir` `:243`, `fs_stat` `:277`, `fs_remove` `:307`, `fs_exists` `:323`)
as **synchronous `pub fn`s**.

### Layer 3 — WebKit's, real, and routed around rather than fixed

This is the part the original investigation got right, and the measurements
below stand. It is narrower than "WebKitGTK ships OPFS disabled", though: the
sync-handle backend does not exist in this port at all, and `navigator.storage`
is gated separately.

1. `webkit_settings_get_all_features()` (all 486 enumerated with a standalone
   C harness) reports these as **disabled by default** in this build:

   ```
   StorageAPI               default=0
   FileSystem               default=0
   FileSystemWritableStream default=0
   AccessHandle             default=0
   ```

   Neither wry 0.55 nor `tauri-runtime-wry` exposes
   `webkit_settings_set_feature_enabled` (wry pins `webkit2gtk = "=2.0.2"`,
   which has no feature-flag binding at all), so an app built on them cannot
   turn them on. `strings` over `libwebkit2gtk-4.1.so.0` finds no `WEBKIT_*`
   env var that flips them either.

2. Even force-enabling all four (standalone GTK + WebKitGTK harness setting
   them via the C API before loading the same dev-server page), OPFS only gets
   *half* way: `navigator.storage.getDirectory()` and `getFileHandle()` work in
   both the main thread and a worker, but

   ```
   FileSystemFileHandle.createSyncAccessHandle()
     → NotSupportedError: Backend does not support this operation
   ```

   with the default web context *and* with an explicit persistent
   `WebKitWebsiteDataManager`. (`createSyncAccessHandle` is `Exposed=Worker`
   only, so the main thread's `TypeError` is spec, not a bug.)

3. Root cause upstream:
   `Source/WebKit/Platform/IPC/SharedFileHandle.cpp` is
   `#if !PLATFORM(COCOA) → return std::nullopt` at every released GTK tag
   (checked: 2.48.0, 2.50.0, 2.52.3, 2.52.5, 2.53.1–2.53.4), and
   `FileSystemStorageHandle.cpp` maps that `nullopt` to
   `BackendNotSupported` → the exact string above. **The sync-access-handle
   backend exists only in the Cocoa port.**

   WebKit trunk gained a `USE(UNIX_DOMAIN_SOCKETS)` implementation on
   2026-08-01 ("[GLib] Enable file system API", ee3749d,
   <https://github.com/WebKit/WebKit>), but it is **in no released tag**, and
   `StorageAPIEnabled` remains `"PLATFORM(COCOA)": true` in
   `UnifiedWebPreferences.yaml` on trunk — and
   `Source/WebCore/page/NavigatorStorage.idl` gates the whole
   `navigator.storage` attribute on it. So even a trunk build would still leave
   `navigator.storage` undefined on GTK. Treat upstream as eventual free
   convergence, not as the plan.

**There is a measured escape hatch for layer 3 that does not need WebKit to
change.** `SharedArrayBuffer` is compiled into WebKitGTK 2.52.3 but switched
off; it is a JSC option, not a WebKit feature flag, and
`JSC_useSharedArrayBuffer=1` enables it. With it set, `Atomics.wait` genuinely
**blocks** inside a Web Worker in the real Tauri binary, and — measured, against
a server with the headers removed — **SAB is present with
`crossOriginIsolated: false`, so no COOP/COEP is required.** The env var can be
set with `setenv()` from inside `main()` before the webview is created (proven
in the C harness), so **no wry or Tauri patch is needed**. That makes a
synchronous, Tauri-IPC-backed fs driver buildable today.

### What this means for this suite

Today the UI→worker leg of the local-model path stays Android-emulator-only, and
what this suite closes is the leg below it — worker→IPC→engine — which was
device-only before. Once layer 1 is fixed this suite can drive the React UI, and
once layer 2 is fixed it can drive the agent worker; at that point it becomes a
real UI+worker lane with no emulator. That is Task 5 of the plan linked above.

One trap for whoever does that: `waitForBoot`'s second marker (`#root` text not
containing "Booting agent") **goes vacuous** the moment layer 1 is fixed.
`src/App.tsx:749` renders "Booting agent…" only when `!client`, and the client
exists whether or not the worker's `init()` later rejects — the measured
post-fix text is `"…Sendinitialising…"` (`src/ui/Footer.tsx:96`), which contains
neither marker. Add a marker that means the worker actually came up before
relying on it.

A corollary worth knowing: **`npm run tauri dev` does not render the app on
Linux either**, for exactly layer 1. That is a pre-existing property of the
repo, not something this suite introduced — and it is the layer that is
trivially fixable.
