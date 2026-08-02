# AGENTS.md

Guidance for AI agents (and humans) working with code in this repository.

For project overview, install instructions, features, and user-facing limitations, see [`README.md`](README.md).

## What you're looking at

PiDroid: native mobile (Android-first) UI for the [Pi AI coding agent](https://pi.dev). Tauri 2.x shell (Rust + WebView), React 19 UI, `@earendil-works/pi-coding-agent` running inside a Web Worker. Roadmap and per-phase deferrals: [`docs/superpowers/plans/2026-05-17-pidroid-phases-overview.md`](docs/superpowers/plans/2026-05-17-pidroid-phases-overview.md). Current implementation vs plans: [`docs/superpowers/audit/2026-05-21-implementation-vs-plans.md`](docs/superpowers/audit/2026-05-21-implementation-vs-plans.md).

## Reference docs (read these for depth)

| Topic | Doc |
|---|---|
| Foreground service architecture | [`docs/architecture/foreground-service.md`](docs/architecture/foreground-service.md) |
| On-device LLM (LiteRT-LM plugins, provider seam, prefix-delta rule) | [`docs/architecture/local-llm.md`](docs/architecture/local-llm.md) |
| OAuth flow + provider registry | [`docs/architecture/oauth-flow.md`](docs/architecture/oauth-flow.md) |
| Security boundary (Rust-side enforcement) | [`docs/architecture/security.md`](docs/architecture/security.md) |
| Slash commands (pi command → PiDroid mapping) | [`docs/architecture/slash-commands.md`](docs/architecture/slash-commands.md) |
| Test infrastructure (3-layer policy, helpers, worker test-seam) | [`docs/dev/test-infrastructure.md`](docs/dev/test-infrastructure.md) |
| CI/CD workflows | [`docs/dev/ci-cd.md`](docs/dev/ci-cd.md) |
| User setup: foreground service permission | [`docs/setup/foreground-service.md`](docs/setup/foreground-service.md) |
| Architectural decisions | [`docs/superpowers/decisions/`](docs/superpowers/decisions/) |
| Phase plans (delivered vs deferred) | [`docs/superpowers/plans/`](docs/superpowers/plans/) |
| Original design spec | [`docs/superpowers/specs/2026-05-16-pidroid-design.md`](docs/superpowers/specs/2026-05-16-pidroid-design.md) |

## Commands

- `npm test` — vitest, `tests/**/*.test.ts`, node env (default suite; keep green)
- `npx vitest run tests/<name>.test.ts` — single file
- `npx vitest -t "<pattern>"` — single test by name
- `npm run test:e2e` — Playwright (real React + mocked Tauri IPC). In the Claude Code remote sandbox the pre-installed Chromium under `/opt/pw-browsers/` is older than the pinned `@playwright/test`, so runs fail with `Executable doesn't exist … chrome-headless-shell`. **Run `npx playwright install chromium` first** — it works in that sandbox (see "Toolchain missing?" below) and fetches the matching build. Only if that is genuinely unavailable, fall back to pointing the config at the old binary: `PIDROID_PW_CHROMIUM_PATH=/opt/pw-browsers/chromium-1194/chrome-linux/chrome npm run test:e2e` (adjust `chromium-<n>` to what is actually there). That fallback pins a stale browser, so prefer the install. The var is read by `playwright.config.ts`; leave it unset in CI/normal dev.
- `npm run test:android` — Android emulator suite; needs a running emulator (see [test-infrastructure.md](docs/dev/test-infrastructure.md))
- `npm run test:desktop` — desktop end-to-end suite: the real Tauri binary under WebDriver against the **real llama.cpp engine over real Tauri IPC** — the only suite that does that without a device. Builds the binary, then runs under `xvfb-run`. Needs `apt install webkit2gtk-driver xvfb` + `cargo install tauri-driver --locked`, and downloads a ~532 MB GGUF on first run. Not in `npm test`. It drives page context, **not** the React UI or the agent worker — but the reason is layered and the first layer is a ~5-line bug in our own stub, not WebKit's (same cause as `npm run tauri dev` not rendering — see that bullet below). See [`tests/desktop/README.md`](tests/desktop/README.md).
- `npm run dev` — browser-only Vite (no Tauri APIs)
- `npm run tauri dev` — Tauri desktop dev. **Does not render the app on Linux today.** The cause is three stacked layers, and only the third is WebKit's — do not read this as one immovable upstream wall:
  1. **Ours, ~5 lines.** `src/agent/opfs-fs-root.ts:133-138` throws a bare `Error("OPFS not available in this environment")` with **no `.code`** into upstream `config.js:381-389`'s module-scope `catch (e) { if (err.code !== "ENOENT") throw e; }`, so `main.tsx`'s import graph dies and `#root` stays empty. Patching only that `catch` in `node_modules` **made the React UI render on Linux desktop** — full tab chrome, zero console errors. An ENOENT-shaped error in our own stub is the production fix, and is semantically right (`existsSync` on that branch already returns `false` rather than throwing).
  2. **Ours, a driver.** One layer down, the agent worker's `init()` rejects at the first `primeSyncHandle` (`src/agent/worker.ts:292`) because pi-coding-agent needs *synchronous* reads and OPFS is our only sync backend. `await initOPFSStub()` (`:275`) silently no-ops first (`src/agent/fs-drivers/opfs-state.ts:230-236`), so the symptom surfaces one step *after* the cause — which is how this got misattributed twice.
  3. **WebKit's, and narrower than this doc used to say.** `navigator.storage` is gated on `StorageAPIEnabled` (Cocoa-only), and the OPFS sync-access-handle backend is `#if !PLATFORM(COCOA) → nullopt` in `SharedFileHandle.cpp` at every released GTK tag — it exists only in the Cocoa port. Nothing in wry/tauri can flip those. But it is routed around rather than fixed: `SharedArrayBuffer` + worker `Atomics.wait` were measured working in the real binary under `JSC_useSharedArrayBuffer=1`, with **no COOP/COEP needed** and no wry patch, which makes a synchronous Rust-backed fs driver over the existing `fs_bridge` commands buildable today.

  Evidence and measurement method: [`tests/desktop/README.md`](tests/desktop/README.md). Staged plan: [`docs/superpowers/plans/2026-08-02-desktop-support.md`](docs/superpowers/plans/2026-08-02-desktop-support.md). Meanwhile use `npm run dev` (browser-only) or the Android targets.
- `npm run android:dev` / `android:build` — Android. Pre-scripts rsync `src-tauri/android/` → `src-tauri/gen/android/`. These fall back to a hardcoded `JAVA_HOME` that is wrong on Debian/Ubuntu; `source scripts/android-env.sh` first and it discovers the right one.
- `npm run build` — `tsc --noEmit && vite build` (type-checks only; no `.js` files emitted)
- `cargo test` / `cargo check` — from `src-tauri/`

## Critical gotchas (read before editing)

These are agent-only context — non-obvious things that have led to silent failures in this codebase. Detailed explanations and end-to-end flow live in the reference docs above.

**Test seam flags.**
- `PIDROID_MOCK_LLM=1` — swaps the worker's `./llm-fetch` import for `src/stubs/llm-fetch-mock.ts` (canned SSE responses; no real LLM calls).
- `PIDROID_TEST_SEAM=1` — exposes `window.__pidroidTest` (set/get/removeCredential and similar helpers) so browser/emulator tests can drive auth state without a UI.

Both Playwright and the Android vitest global setup set these flags. Production builds set neither.

**Compiled JS artifacts from manual `tsc -b`.** `npm run build` uses `tsc --noEmit` so no `.js` files are emitted. If you run `tsc -b` directly it _will_ drop `.js` files next to `.ts` sources (gitignored but persistent). Vite and vitest prefer `.ts/.tsx`; Playwright matches `*.spec.ts`. If a test appears to run twice, check for a stale `.js` twin.

**Worker import order matters.** `src/agent/worker.ts` imports `../stubs/process-shim`, then `./worker-tauri-proxy`, then sets `globalThis.fetch = llmFetch` before any other import. These run before `@tauri-apps/api` or `pi-coding-agent` evaluate. Do not reorder.

**Workers don't get `__TAURI_INTERNALS__` on Android.** Wry only injects it into the main document. `src/agent/worker-tauri-proxy.ts` installs a worker-side stub that postMessages to `src/lib/worker-tauri-host.ts` on the main thread. `attachWorkerTauriHost(worker)` must run **before** `new PiRpcClient(worker)` — see `src/App.tsx`.

**`llm_set_active_provider` runs on the main thread.** Workers have no Tauri IPC for one-shot setup; the main `App` component invokes it after boot. The worker mirrors it via `setLlmActiveProvider("anthropic")` for OAuth bearer-token lookup only.

**Android WebView nested workers fail.** WebView 148 rejects any worker spawned from inside a worker. The JavaScript tool's engine worker is spawned from the main thread via the `__tauri` proxy (`spawn_js_engine_worker`) and the port is transferred into the agent worker. See `spawnJsEngineWorker` in `src/agent/worker-tauri-proxy.ts` + `src/lib/worker-tauri-host.ts`.

**OPFS sync-handle priming.** `src/stubs/node-fs.ts` is OPFS-backed. Sync reads/writes only work if a sync handle for the path is in the pool. Contract: `await initOPFSStub()` once at worker boot, then `await primeSyncHandle(pathParts(path))` **before** any sync read/write of a file that may have been written in a **previous** session — this includes `SessionManager.create()`/`continueRecent()`/`list()`, `ResourceLoader` getters, and `get_skill_content`. The boot walk populates the shadow tree (existsSync/statSync/readdirSync stay correct) but does **not** pre-open handles, so it is not a priming safety net. Same-session write-then-read is covered by the deferred-write buffer and needs no priming. Full rules: [`docs/superpowers/specs/2026-07-21-opfs-handle-priming-separation-design.md`](docs/superpowers/specs/2026-07-21-opfs-handle-priming-separation-design.md).

Two traps that have bitten us:
- **Reads triggered *through* upstream APIs are the dangerous ones, and a `src/`-only grep won't find them.** `SessionManager.continueRecent()` → `findMostRecentSession()` → `readSessionHeader()` reads *every* session file's header (in `node_modules`, not `src/`) before any active session is selected. When you call a new `pi-coding-agent` method that reads files, prime the whole candidate set up front (see `primeSessionHandles` in `src/agent/prime-session-handles.ts` and `primeResourceHandles` in `opfs-resource-loader.ts`).
- **The "handle not primed" throw can be swallowed.** Upstream `readSessionHeader` wraps its read in try/catch and returns null on a miss, so a missing prime degrades *silently* (dropped session, not a crash). The `OpfsDriver` therefore also `console.error`s an `[pidroid] OPFS handle-not-primed miss` canary at every miss; `tests/android/session-resume.spec.ts` asserts that marker never appears across a boot/resume cycle. Do not rely on the throw alone.

**Android custom sources live in `src-tauri/android/` (shadow dir).** `scripts/sync-android-sources.sh` rsyncs that tree to `src-tauri/gen/android/` via `pre-android:*` npm hooks. Edit only in `src-tauri/android/`. We tried a Tauri plugin and reverted — see [`docs/superpowers/decisions/2026-05-20-shadow-dir-vs-tauri-plugin.md`](docs/superpowers/decisions/2026-05-20-shadow-dir-vs-tauri-plugin.md).

**`src-tauri/gen/` is gitignored; regenerate it from scratch on every fresh checkout or worktree.** Never create a symlink from a worktree's `src-tauri/gen` to the main repo's — Gradle's `rootDirRel = "../../../"` follows symlinks, making Cargo compile the main repo's source instead of the worktree's. Setup is two commands: `npm install` (installs JS deps including `@a2ui` packages — missing these causes build/test failures), then `npm run android:init` (runs `tauri android init` + `android:sync-sources`). After that, `npm run test:android:build` works normally — `tauri android build` runs Cargo via `cargo_mobile2` *before* calling Gradle, which populates `gen/android/app/src/main/java/app/pidroid/generated/` with the wry/tauri Kotlin codegen files (`TauriActivity.kt` etc.) that Gradle's Kotlin compiler needs.

**Worker test-seam channel is intentionally NOT Pi RPC.** OPFS writes from test code route through the worker via a marker-tagged envelope (`__pidroidWorkerTest: true`) — not via Pi RPC commands. Pollution of the typed protocol with test-only commands was explicitly rejected. See [`docs/dev/test-infrastructure.md`](docs/dev/test-infrastructure.md#worker-test-seam-channel) for the pattern and when to use it.

**quickjs-emscripten's asyncify variant breaks on the second sequential host call.** `newAsyncifiedFunction`'s "one suspended execution" model looks fine for a single `await hostFn()`, but a *second* one in the same program crashes with `QuickJS: cannot handle error in suspended function ... Lifetime not alive` and the run never settles — reproduced in plain Node, no browser/worker involved (see `docs/superpowers/decisions/2026-07-14-js-tool-quickjs-wasm.md`'s "Correction" section). `src/agent/js-engine/quickjs-engine.ts` uses the plain **release SYNC** variant instead, with host calls bridged via `ctx.newFunction` + `ctx.newPromise(nativePromise)` (the "async on host, sync in QuickJS" deferred-promise pattern) rather than `newAsyncifiedFunction`. If you're tempted to reach for the asyncify variant for a new host-callable API, don't — this bug affects any guest program that calls out to the host more than once.

**Binary invoke bodies never cross Android IPC raw.** Tauri's Android IPC cannot POST raw bodies, so `fs_write_bytes`/`net_fetch` bodies are base64-wrapped as `{"__pidroidRawBase64": ...}` by `wrapBinaryInvokeBody` (main webview, Android only; desktop stays raw) and `wrapServiceInvokeArgs` (foreground-service JNI hop, which is string-only in BOTH directions — raw results come back base64 via the `InvokeResponseBody::Raw` arm in `service_ipc.rs`). Rust's `invoke_body_bytes` is the single unwrap point and rejects bare `Uint8Array` number-array stringification; callers normalize results with `invokeResultToBytes`. Don't "optimize away" the string checks in `invokeResultToBytes` or the marker wrap — they are the Android path.

**A new Tauri plugin command lives in THREE places, enforced independently.** Adding a `#[tauri::command]` to a `src-tauri/plugins/*` plugin means editing all of: (1) the `generate_handler![...]` list in the plugin's `src/lib.rs`; (2) `const COMMANDS: &[&str]` in the plugin's `build.rs` (this generates the per-command ACL permission files); (3) `allow-<kebab-name>` in `permissions/default.toml`'s `[default]` set (granted to the app as `<plugin>:default` via `src-tauri/capabilities/*.json`). Miss #2 or #3 and the command compiles fine but is rejected at invoke time with **`<plugin>.<cmd> not allowed. Command not found`** — an error that reads like a wiring bug, not an ACL gap. `tests/tauri-plugin-command-consistency.test.ts` guards all three against drift, so a miss fails `npm test` instead of surfacing only on-device. (The end-to-end wire also needs `models.rs` args/response structs, `mobile.rs` `run_mobile_plugin(...)`, a `desktop.rs` stub, and the Kotlin `@Command` — but those fail at compile/`tsc` time; only the ACL trio fails silently.)

**`tauri-plugin-local-llm` now dual-pins a second crate, `llama-cpp-2`/`llama-cpp-sys-2`, at exactly `=0.1.153`.** That version is a *floor* we own a shim for, not a frozen dead end — see [`docs/superpowers/decisions/2026-08-01-llama-cpp-version-choice.md`](docs/superpowers/decisions/2026-08-01-llama-cpp-version-choice.md) for why `0.1.146` is a dead end (no `n_rs_seq`/recurrent-state rollback, no tool-calling FFI) and what raising the pin later would need to re-check (the `common_chat_*` shim's link surface, the vendored `llama.cpp` submodule's API). Both crates are pinned with `=`, not `^`, on purpose: `llama-cpp-2` declares its own `llama-cpp-sys-2` dependency with a caret, so an unpinned facade would happily resolve against a *different* sys version than the one actually vendored, and `build.rs` locates the vendored headers by a version-literal `$CARGO_HOME/registry/src` path — a skewed pair fails only after ~3.5 min of wasted CMake, not at `cargo check`.

**`ANDROID_NDK_ROOT` is load-bearing for `llama-cpp-sys-2`'s CMake build**, not just for Gradle/Kotlin. `llama-cpp-sys-2` is a CMake-based sys crate — it compiles llama.cpp's C/C++ sources on every `cargo build`/`cargo check --target aarch64-linux-android`, not just links a prebuilt library — and its build script needs `ANDROID_NDK_ROOT` to find the NDK's CMake toolchain file. `source scripts/android-env.sh` sets it; without it the sys crate's build script fails loudly during the Android target build (not silently, but easy to misattribute to something else if you don't know this crate is CMake-based).

**A `tauri-plugin-local-llm` cdylib can link with dangling `common_chat_*` symbols and report SUCCESS.** `libpidroid_lib.so` is a cdylib, and rustc applies no `-Wl,--no-undefined` to cdylibs. If nothing in the Rust link graph actually *references* `llama_cpp_2` (an easy mistake in a plugin with two engines, since only the `llama-cpp` branch touches it), rustc silently drops the `llama-cpp-2`/`llama-cpp-sys-2` rlibs — and the `libllama-common.a` link flag with them — from the final `.so`. The link succeeds with exit 0; every `common_chat_*` symbol (the hand-written shim's whole reason for existing — see `docs/architecture/local-llm.md`'s "Build and toolchain (llama.cpp only)") is undefined, and the failure only surfaces as a `dlopen` error on-device at model-load time, far from the actual cause. [`scripts/check-llama-shim-symbols.sh`](scripts/check-llama-shim-symbols.sh) is the guard — it `llvm-nm`-inspects the built `.so` and asserts zero undefined `common_chat_*` symbols AND at least one defined `common_chat_*`/`pidroid_chat_*` symbol (so the check can't pass vacuously against a library that never linked the shim at all). It runs automatically via the npm `post*` hooks on `test:android:build`/`build:apk`; a plain `cargo check` (even `--target aarch64-linux-android`) proves nothing about this, because `cargo check` does not link.

## Android verification is mandatory for worker-side changes

If you modify any of these, you MUST run `npm run test:android` (or a targeted subset such as `tests/android/javascript.spec.ts`) before reporting DONE:

- `src/agent/**` (agent worker, JS engine manager/worker, fs syscall impls)
- `src-tauri/src/**` (Rust commands, asset serving, fs_bridge)
- `src/lib/worker-tauri-host.ts` / `src/agent/worker-tauri-proxy.ts`

Unit tests are NOT sufficient — WASM instantiation, MessagePort transfers, and the real Tauri-IPC plumbing only fully exercise on a real Android WebView. A green unit suite paired with a red Android suite has happened multiple times in this project.

**Time budget:** a targeted subset (e.g. `tests/android/javascript.spec.ts`, incremental APK build + install + one spec) runs fast; `test:android` ~5 min (full suite). Both fit in any agent budget.

**Emulator missing?** `$HOME/Android/Sdk/platform-tools/adb devices` to check; if empty, start one via `emulator -list-avds` + `emulator -avd <name> -no-snapshot-load &` + `adb wait-for-device`. If you genuinely can't, REPORT BLOCKED — do not silently skip verification.

**Toolchain missing? Install it — don't report BLOCKED.** In the Claude Code web/remote sandbox the container starts with no Android SDK, no NDK, no JDK and a Playwright browser that doesn't match the pinned `@playwright/test`. That is a bare container, not a restriction: outbound HTTPS works (`dl.google.com`, `crates.io`, apt) and you have root.

```bash
npm install                                          # first — the Playwright step below needs it
bash scripts/setup-android-env.sh --with-playwright   # ~20 min, mostly download; idempotent
source scripts/android-env.sh                         # in every shell that builds Android
npm run android:init                                  # regenerates the gitignored src-tauri/gen/
```

Drop `--with-playwright` if you only need Android; it is an unrelated ~150 MB download.

Versions live in [`scripts/android-versions.env`](scripts/android-versions.env) — one file, checked against every Gradle module, the workflows and `package.json` by `tests/android-versions-consistency.test.ts`, so it cannot drift. `.github/workflows/android-build.yml`'s cargo-check job sources the same `android-env.sh`, so that path is identical locally and in CI (the APK build goes through `tauri android build`, which derives its own env from `NDK_HOME`). `android-env.sh` prefers the pinned NDK and falls back to whatever the runner image provides.

What that buys you, in ascending cost: `cargo check --target aarch64-linux-android` (~2 min) type-checks the `#[cfg(target_os = "android")]` code — a plain host `cargo check` skips it entirely and proves nothing about JNI. `npm run test:android:build` (~10 min) additionally compiles the Kotlin and links resources, so it catches manifest/`res/` and Kotlin-signature breakage. Neither runs a device, but both are far better than "unverified".

Only the **emulator** is genuinely unavailable there (no KVM), so `npm run test:android` stays blocked — everything short of it is not. Report BLOCKED for the emulator layer, never for a missing toolchain.

If Playwright specs still fail at worker boot after all that, suspect the environment before your diff — confirm by running a spec you didn't touch.

**Cycle budgets** (e.g., "3-cycle limit") mean *stop iterating after that many failed attempts*. They do NOT mean "skip Android if budget might be tight." Run at least once.

## Test coverage requirements for new features

Three-layer policy in [`docs/dev/test-infrastructure.md`](docs/dev/test-infrastructure.md). Summary:

1. **Unit tests (vitest, Node env)** — required for every new function/module with non-trivial behavior.
2. **Playwright E2E** — required for any user-visible UI feature.
3. **Android emulator** — required for any feature that depends on platform-specific behavior (CSP, WASM instantiation, MessagePort, real Tauri IPC, Android fs semantics).
4. **Journey tests** (`tests/e2e/*-journey.spec.ts`) — required when a task involves navigating between two or more tabs, a setting in one tab affecting another tab's behaviour, or state that must survive a component unmount/remount. Write the journey spec before implementing the feature; it is the acceptance criterion. See `docs/dev/test-infrastructure.md` § "Journey Tests".

When in doubt about #3: if a bug like "extension load works in unit tests but fails on Android because CSP blocks indirect eval" would slip past, you needed an Android test.

Every task in a phase plan should declare which layers it requires. Default: layers 1–3 for all tasks; add layer 4 for any cross-tab or cross-feature task.

**Bug shapes that have slipped past us before**: wire-shape mismatches, persistence cycle gaps, re-apply path gaps, worker-restart gaps. Each has a matching test pattern. See `docs/dev/test-infrastructure.md` § "Common bug shapes" before writing tests for any feature that touches wire types, persisted state, save handlers, or worker-side state.

## Architecture (one-paragraph orientation)

Two processes inside the WebView: UI on the main thread, `pi-coding-agent`'s `AgentSessionRuntime` in a Web Worker, connected via Pi RPC (typed `MessageChannel`-style protocol, contract in `src/pi-rpc/types.ts`). The Agent Worker constructs services (`createStrongholdAuthStorage`, `ModelRegistry`, `SettingsManager`, `NullResourceLoader`) and provides Tauri-backed Operations (`readOps`, `writeOps`, `editOps`, etc.) to pi-coding-agent's tool factories. **Security enforcement lives in Rust**, not JS — see [`docs/architecture/security.md`](docs/architecture/security.md). On Android, a foreground service (`AgentService.kt`) can host the worker in a hidden WebView so it survives backgrounding — see [`docs/architecture/foreground-service.md`](docs/architecture/foreground-service.md). Node-only deps (`pi-coding-agent` and friends) are stubbed via `vite.config.ts` aliases in `src/stubs/`. `src-tauri/plugins/*` are self-contained Tauri mobile plugins (own Rust crate + Kotlin library module, wired in by Tauri's own build system, not the shadow-dir sync), compiled via the standard Android build; the `tauri-plugin-local-llm` plugin requires the K2/KGP 2.4.10 toolchain bump `scripts/sync-android-sources.sh` now applies — see [`docs/architecture/local-llm.md`](docs/architecture/local-llm.md).

`VIRTUAL_CWD = "/"`. pi-coding-agent resolves relative→absolute paths inside the worker; the adapter strips the leading "/" and Tauri's `fs_bridge` prepends the real sandbox root (`app_data_dir`).

**Session storage:** JSONL files at OPFS path `home/user/.pi/agent/sessions/<safe-cwd>/<file>`. `safe-cwd` is `--<cwd-with-slashes-as-dashes>--`. Worker boot runs a best-effort prune sweep that removes OPFS files not in `SessionManager.list(VIRTUAL_CWD)`.

## Test infra (one-paragraph)

`vitest.config.ts` (default): node env, `tests/**/*.test.ts`, Vite Node-stub aliases applied. `vitest.android.config.ts`: `tests/android/**/*.spec.ts`, `fileParallelism: false` (specs drive the device lifecycle — force-stop + clear data — and would race). `tests/android/global-setup.ts` spawns Vite with `PIDROID_E2E=1` and runs `adb reverse tcp:1420 → 1420` so the emulator can reach the host's dev server. Debug APK is used because Wry only enables WebView CDP in debug builds. `playwright.config.ts`: real stack with Tauri IPC mock from `tests/e2e/fixtures/tauri-mock.ts`; `workers: 1` because OPFS quotas are per-origin.

Full details + helpers + the boot-marker constant: [`docs/dev/test-infrastructure.md`](docs/dev/test-infrastructure.md).

## Conventions

- TS strict mode; `verbatimModuleSyntax`; `noUnusedLocals`/`noUnusedParameters` are on — unused imports/params break the build.
- **Dynamic `import()` inside function bodies is a style bug unless justified.** If a module can be imported statically at the top of the file, it must be. A mid-function `await import(...)` implies an intentional deferral (lazy-loading, circular-dependency break, conditional platform load) — without a comment explaining why, treat it as an accident and hoist it. Before adding a dynamic import, check whether the module is already imported elsewhere in the same file.
- **Type composition with upstream**: import `@earendil-works/pi-*` types directly when a Pi RPC type would be structurally identical to an upstream type. Don't redeclare. Compose or map when there's a real reason to differ. Pi is pinned; we want compile-time errors on upstream renames, not silent wire-shape drift. See `docs/dev/test-infrastructure.md` § "Type composition with upstream" for the patterns and the May 2026 drift incident that motivated this.
- **Never import `@earendil-works/pi-ai/compat`.** It is a temporary shim slated for upstream removal. Use the pi-ai root, `@earendil-works/pi-ai/providers/all` (`getBuiltinModel`/`getBuiltinModels`/`getBuiltinProviders`), or `ModelRuntime`/`Models` methods. Enforced by `tests/no-pi-ai-compat-import.test.ts`.
- Decisions worth preserving go in `docs/superpowers/decisions/`. New plans go in `docs/superpowers/plans/`.
- **`@pidroid/widgets`**: Path alias (tsconfig + vite.config) resolving to `src/agent/widgets/index.ts`. Worker-side extensions import pre-built widgets and shared types via this alias. Only accessible from code that runs inside the worker bundle (not renderer code).
