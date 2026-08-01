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
| a GGUF | the model under test | downloaded on first run into `~/.cache/pidroid-test-models` (~532 MB), or pre-place it there |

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

## Known limitation: the UI and agent worker cannot run on WebKitGTK

This suite drives **page context → real Tauri IPC → real engine**. It does
*not* drive the React UI or the agent worker, and that is not a design choice.

PiDroid's frontend cannot start on WebKitGTK 2.52 (Ubuntu 24.04's
`libwebkit2gtk-4.1-0` 2.52.3), the only WebView Tauri has on Linux. Evidence,
measured on this machine:

1. `navigator.storage` is `undefined` in the app's page — with and without
   `TAURI_WEBVIEW_AUTOMATION`, and in a secure context
   (`window.isSecureContext === true`). So `src/agent/opfs-fs-root.ts`'s
   `isOpfsEnv` is false, `src/stubs/node-fs.ts` throws
   `Error: OPFS not available in this environment`, and pi-coding-agent's
   `prompt-templates` module — which does a sync read at module scope — takes
   `main.tsx`'s whole import graph down with it. React never mounts; `#root`
   stays empty forever.

2. The cause is runtime feature flags, not a secure-context or data-store
   problem. `webkit_settings_get_all_features()` reports these as
   **disabled by default** in this build:

   ```
   StorageAPI               default=0
   FileSystem               default=0
   FileSystemWritableStream default=0
   AccessHandle             default=0
   ```

   Neither wry 0.55 nor `tauri-runtime-wry` exposes
   `webkit_settings_set_feature_enabled`, so an app built on them cannot turn
   them on.

3. Even force-enabling all four (verified with a standalone GTK + WebKitGTK
   harness that sets them via the C API before loading the same dev-server
   page), OPFS only gets *half* way: `navigator.storage.getDirectory()` and
   `getFileHandle()` work in both the main thread and a worker, but

   ```
   FileSystemFileHandle.createSyncAccessHandle()
     → NotSupportedError: Backend does not support this operation
   ```

   with the default web context *and* with an explicit persistent
   `WebKitWebsiteDataManager`. The OPFS sync-handle backend
   `src/agent/fs-drivers/opfs.ts` is built on is not implemented in this port.

So the UI→worker leg of the local-model path stays Android-emulator-only.
What this suite closes is the leg below it — worker→IPC→engine — which was
device-only before.

A corollary worth knowing: **`npm run tauri dev` cannot render the app on
Linux either**, for exactly reason (1). That is a pre-existing property of the
repo, not something this suite introduced.
