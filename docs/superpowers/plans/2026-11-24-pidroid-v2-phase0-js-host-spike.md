# PiDroid v2 Phase 0 (Spike 0.1: JS Host) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Prove that Pi Durable runs inside a QuickJS-ng runtime owned by a Rust core, on Linux and on a Pixel 10 Pro, and measure it against spike 0.1's gates. The code written here becomes the base of Phase 1.

**Architecture:**

- `core/` is a Rust workspace:
  - `pidroid-core`: the agent runtime (a QuickJS-ng actor on its own thread), Web API shims, allowlist-backed `fetch` with secret binding, a locked-down SQLite facade, and `Agent`, which boots the JS bundle;
  - `pidroid-cli`: a headless driver;
  - `test-support`: a scriptable streaming HTTP server for tests.
- `runtime-js/` is bundled by esbuild into one ESM file. It contains Pi Durable, pi-ai, `@a2ui/agent` (bundled only for the `Intl` audit) and PiDroid's `harness-adapter`, with Node built-ins aliased to shims.
- `android/spike-app/` is a minimal Kotlin app that loads `pidroid-core` over JNI for on-device runs.

**Tech stack:**

- Rust 1.92 (stable). All crate versions and features are under Global Constraints.
- Node 22.19 or newer and npm, used only for building the bundle. Node's built-in type stripping runs `.ts` unit tests.
- Android: NDK r29, Gradle 9, AGP 9, Kotlin 2.4, `cargo-ndk` 4.1.2; `minSdk` = `targetSdk` = 37 (Android 17).

**Spec:** [`docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md`](../specs/2026-11-24-pidroid-v2-architecture-design.md). Read §6.3, §7.2, §7.3 (Secrets, Network egress), §7.4, §11 "Phase 0" and §14.

**Owner decisions:** [`docs/superpowers/decisions/2026-11-24-pidroid-v2-owner-decisions.md`](../decisions/2026-11-24-pidroid-v2-owner-decisions.md): OD-5, OD-13, OD-18, OD-20, OD-25, OD-30, OD-32.

## Global Constraints

### JS dependencies

Pin these exactly, with no `^` or `~`:

- `@earendil-works/pi-durable` 1.6.0
- `@earendil-works/pi-ai` 1.6.0
- `@earendil-works/chord` 1.6.0
- `@a2ui/agent` 0.2.1

Dev dependencies, also exact: `esbuild` 0.28.2, `typescript` 6.0.3.

Do not add a test framework. Durable's conformance cases take a plain assertions object.

Commit `runtime-js/package-lock.json`.

### Rust dependencies

Use `core/Cargo.toml` `[workspace.dependencies]` with exact versions, and commit `Cargo.lock`.

| Crate | Version | Settings |
|---|---|---|
| `rquickjs` | 0.14.0 | features `["parallel", "futures", "loader", "macro"]`. **Do not** enable `allocator`/`rust-alloc`, because they disable `set_memory_limit`. |
| `rusqlite` | 0.43.0 | features `["bundled", "hooks", "limits"]` |
| `reqwest` | 0.13.5 | `default-features = false`, features `["rustls-no-provider", "stream", "http2"]` |
| `rustls` | 0.23.46 | `default-features = false`, features `["ring", "std", "tls12", "logging"]`. Without `default-features = false`, aws-lc-rs and its cmake requirement come back. |
| `webpki-roots` | 1.0.12 | Root certificates. `Egress` builds its own `rustls::ClientConfig` (ring provider, these roots) and passes it with `ClientBuilder::use_preconfigured_tls`, so reqwest's platform verifier, which needs JNI setup on Android, is never used. |
| `tokio` | 1.54.1 | features `["rt", "rt-multi-thread", "macros", "sync", "time", "net", "io-util"]` |
| `async-trait` | 0.1.92 | |
| `log` | 0.4.35 | |
| `android_logger` | 0.15.1 | Android only: routes `log` to logcat |
| `tempfile` | 3.27.0 | tests only |
| `thiserror` | 2.0.21 | |
| `futures` | 0.3.34 | |
| `serde` | 1 | `derive` |
| `serde_json` | 1.0.154 | |
| `sha2` | 0.11.1 | SHA-256/384/512 only; `subtle.digest` does not offer SHA-1 |
| `getrandom` | 0.4.3 | |
| `uuid` | 1.29.3 | `v4` |
| `url` | 2.5.9 | |
| `base64` | 0.23.1 | |
| `bytes` | 1.12.2 | |
| `jni` | 0.22.4 | Android only |
| `hyper` | 1.13.0 | `test-support` only, features `["server", "http1"]` |
| `hyper-util` | 0.1.21 | `test-support` only, features `["tokio"]` (for `TokioIo`) |
| `http-body-util` | 0.1.5 | `test-support` only |

### Cargo features and test commands

- `pidroid-core` declares `[features] test-hooks = []`.
- Integration tests that use test hooks are declared as `[[test]] name = "<file>" required-features = ["test-hooks"]`.
- Run tests with `cargo test --workspace --features pidroid-core/test-hooks`.
- `pidroid-cli` forwards the feature (`test-hooks = ["pidroid-core/test-hooks"]`) and has dev-dependencies `test-support`, `tokio` and `tempfile`.

### Boundary encoding

Every host call takes and returns one JSON string. Values JSON can't hold directly are encoded as tagged objects:

- bytes: `{"$b64":"<base64>"}`;
- `bigint`: `{"$bigint":"<decimal>"}`;
- `undefined`: dropped.

`runtime-js/src/boundary.ts` (Task 2) is the only JS module that encodes or decodes these. `pidroid-core/src/boundary.rs` is its Rust counterpart.

### Host errors

A failed host call rejects in JS with an `Error` whose `message` is `"<Code>: <detail>"`. Tests match on `<Code>` only. Codes:

- `OriginNotAllowed`
- `PlaceholderMisuse`
- `Network`
- `SqlDenied`
- `SqlError`
- `BadHandle`
- `Aborted`

### Secrets

Secrets never enter JS. The runtime sees only the placeholder `pidroid-secret:anthropic` (OD-30, spec §7.3).

Rust substitutes `<prefix><value>` for the placeholder **only** when all of these hold:

- the header name matches `binding.header` (case-insensitive);
- the header value equals `<prefix>pidroid-secret:<name>`;
- the request origin is in `binding.origins`.

The substring `pidroid-secret:` anywhere else (method, URL, any other header, body) refuses the request with `PlaceholderMisuse` before any byte is sent.

Anthropic binding: header `x-api-key`, prefix `""`, origin `https://api.anthropic.com`.

### SQLite

- Before the authorizer is installed, set `PRAGMA journal_mode=WAL` and `PRAGMA synchronous=NORMAL`, and set `Limit::SQLITE_LIMIT_ATTACHED` to 0.
- The authorizer then denies:
  - `Attach` and `Detach` (this also blocks `VACUUM INTO`);
  - any `Function` named `load_extension`;
  - every `Pragma` except `user_version` (read or write), `table_info`, `index_list`, `index_info` and `foreign_key_list`.
- Raise the allowlist only from pragmas the storage conformance run actually issues. Record each addition in the spike report.
- Statement length is capped at 1 MiB (`SQLITE_LIMIT_SQL_LENGTH`), and blob or string values at 16 MiB (`SQLITE_LIMIT_LENGTH`).

### Runtime limits

- Agent runtime heap cap: 256 MiB.
- CPU budget: 2 s per **slice**. A slice starts whenever Rust hands control to JS:
  - a `call`, `load_module` or module evaluation;
  - shim installation;
  - a host-promise resolution;
  - a timer callback;
  - a `fetch_read` resolution.

  The slice timestamp is set to "now" at each of these points, before JS runs, so evaluation never starts already over budget. Time the runtime spends awaiting the host does not count.

### Deferred to Phase 1

Name these deferrals in the spike report:

- the capability broker and approvals;
- SSRF filtering on resolved IPs;
- audit logging;
- the full `ExecutionEnv` and env conformance (OD-32);
- bytecode precompilation (boot is measured from source; spec §7.2);
- the `restartLimit` value (spec §14).

### Performance guidelines

These are guidelines under OD-18, not gates:

- boot within 300 ms;
- in-process runtime overhead per turn under 50 ms, excluding model time.

The project owner decides on narrow misses.

## Review Focus

1. **SQL tries to reach another file** (`ATTACH`, `VACUUM INTO`, `load_extension`). It is refused with `SqlDenied`, and no other file is created. *Tests in Task 7.*
2. **The placeholder shows up in the wrong place:** in a body, in a URL, or toward an unbound origin. Nothing is sent, and the error is `PlaceholderMisuse`. On a redirect to an origin outside the binding, the substituted credential header is stripped and the request continues; it is sent only if that origin is allowlisted. *Tests in Tasks 6 and 8.*
3. **The process is killed mid-stream.** After `resume`, the transcript has exactly one user entry and one non-aborted assistant entry. *Test in Task 9.*
4. **A runaway script** (a busy loop or heap growth). It ends with `CpuBudgetExceeded` or `HeapExhausted` within 1 s of the limit. The host stays alive, and later calls return `Poisoned`. *Test in Task 3.*
5. **Multi-byte UTF-8 or binary data split across chunk boundaries.** It arrives intact through `fetch`. *Test in Task 6.*

---

## File structure

**Repository root:**

| Path | Contents |
|---|---|
| `.gitignore` | (modify) add `core/target/`, `runtime-js/node_modules/`, `runtime-js/dist/`, `android/spike-app/app/build/`, `android/spike-app/.gradle/` |

**`core/`:**

| Path | Contents |
|---|---|
| `Cargo.toml` | workspace with `[workspace.dependencies]` |
| `Cargo.lock` | |
| `crates/test-support/Cargo.toml` | |
| `crates/test-support/src/lib.rs` | `ScriptedServer` (Task 5) |
| `crates/pidroid-core/Cargo.toml` | `crate-type = ["rlib", "cdylib"]` |
| `crates/pidroid-core/build.rs` | checks that `runtime-js/dist/agent.mjs` exists, with a clear error. `conformance.mjs` is not built in: tests read it from disk at run time, and Android passes it in. |
| `crates/pidroid-core/src/lib.rs` | modules; `pub use` of the public API |
| `crates/pidroid-core/src/boundary.rs` | JSON tagged-value helpers |
| `crates/pidroid-core/src/runtime/mod.rs` | `AgentRuntime`, `RuntimeError`, `RuntimeLimits`, `HostFn` |
| `crates/pidroid-core/src/runtime/actor.rs` | `RuntimeHandle` (dedicated thread, command channel) |
| `crates/pidroid-core/src/runtime/quickjs.rs` | `QuickJsRuntime` |
| `crates/pidroid-core/src/shims/mod.rs` | `install_shims` |
| `crates/pidroid-core/src/shims/globals.js` | JS half of the shims |
| `crates/pidroid-core/src/shims/natives.rs` | Rust half of the shims |
| `crates/pidroid-core/src/egress/mod.rs` | `Egress`, `EgressConfig`, `host_fns` |
| `crates/pidroid-core/src/egress/secrets.rs` | `SecretBinding`, placeholder scanning and substitution |
| `crates/pidroid-core/src/storage/mod.rs` | `SqliteHost`, `host_fns` |
| `crates/pidroid-core/src/storage/authorizer.rs` | the authorizer |
| `crates/pidroid-core/src/agent.rs` | `Agent` |
| `crates/pidroid-core/src/jni.rs` | `#[cfg(target_os = "android")]` |
| `crates/pidroid-core/tests/` | `runtime_basic.rs`, `runtime_limits.rs`, `shims.rs`, `egress.rs`, `storage_facade.rs`, `storage_conformance.rs`, `turn.rs`, `intl.rs` |
| `crates/pidroid-core/tests/fixtures/anthropic_hello.sse` | |
| `crates/pidroid-cli/Cargo.toml` | |
| `crates/pidroid-cli/src/main.rs` | |
| `crates/pidroid-cli/tests/kill_resume.rs` | |

**`runtime-js/`:**

| Path | Contents |
|---|---|
| `package.json` | scripts: `build`, `build:conformance`, `typecheck`, `test`, `intl-audit` |
| `package-lock.json` | |
| `tsconfig.json` | `strict`, `noEmit`, `module`/`moduleResolution` `bundler` |
| `build.mjs` | `node build.mjs [--conformance]` |
| `src/boundary.ts` | `encode(v): string`, `decode<T>(s): T` |
| `src/host.ts` | `hostCall<T>(name, args): Promise<T>` over `globalThis.__host` |
| `src/storage.ts` | `hostSqliteDatabase(name): Promise<SqliteDatabase>` |
| `src/harness-adapter.ts` | `boot`, `submit`, `resume`, `transcript`, `restartCount` |
| `src/conformance.ts` | `runStorageConformance()` (conformance bundle only) |
| `src/intl-polyfill.ts` | installed first, only if Task 10 needs it |
| `src/node-shims/*.ts` | one file per aliased built-in, listed in Task 1 Step 3 |
| `src/entry.ts` | imports everything and re-exports the `harness-adapter` API |
| `scripts/intl-audit.mjs` | |
| `test/bundle.test.mjs` | `node --test` |
| `test/boundary.test.mjs` | `node --test`, importing `../src/boundary.ts` directly (Node type stripping) |

**`android/spike-app/`:**

| Path | Contents |
|---|---|
| `settings.gradle.kts`, `build.gradle.kts` | |
| `app/build.gradle.kts` | `minSdk` = `targetSdk` = 37; `ndkVersion` is r29 |
| `app/src/main/AndroidManifest.xml` | `INTERNET` permission |
| `app/src/main/java/app/pidroid/spike/MainActivity.kt` | |
| `app/src/main/java/app/pidroid/spike/Native.kt` | |
| `app/src/main/assets/` | `anthropic_hello.sse` and `conformance.mjs`, copied by a Gradle task from `core/.../fixtures` and `runtime-js/dist`. `agent.mjs` is built into the library. |

**`docs/superpowers/spikes/2026-11-24-spike-0.1-js-host.md`** — the spike report.

---

### Task 1: Workspace and Node-free bundle

**Files:**
- Create: everything under `core/` listed in the file structure, as empty or stub files only where later tasks fill them in
- Create: `runtime-js/{package.json,package-lock.json,tsconfig.json,build.mjs,src/entry.ts,src/harness-adapter.ts,src/node-shims/*.ts,test/bundle.test.mjs}`
- Modify: `.gitignore`

**Interfaces:**
- Produces: `runtime-js/dist/agent.mjs` (from `npm run build`) and `runtime-js/dist/conformance.mjs` (from `npm run build:conformance`, which adds `src/conformance.ts` to the entry).
- `src/entry.ts` imports, so they are really bundled:
  - `Harness`, `createRegistry` and `AssistantEntry` from `@earendil-works/pi-durable`;
  - `SqliteStorage` from `@earendil-works/pi-durable/storage/sqlite`;
  - `createModels` from `@earendil-works/pi-ai/models`;
  - `anthropicProvider` from `@earendil-works/pi-ai/providers/anthropic`;
  - `BACKGROUND_CONTEXT` from `@earendil-works/chord/context`;
  - the `@a2ui/agent` root, **re-exported** as `export * as a2ui from "@a2ui/agent"` so esbuild can't drop it (the package declares `sideEffects: false`).

  `harness-adapter.ts` exports stubs with the Task 8 signatures, so the bundle has its final shape.

- [ ] **Step 1: Write the failing test.** `test/bundle.test.mjs` reads esbuild's metafile, `dist/agent.meta.json`, and asserts:

  ```js
  const inputs = Object.keys(meta.inputs);
  const externals = Object.values(meta.outputs).flatMap(o => o.imports).filter(i => i.external);
  assert.deepEqual(externals, [], "no external (unbundled) imports");
  assert.ok(!inputs.some(p => /^node:|^(fs|path|os|crypto|child_process|http|https|net|stream|url|util|zlib|buffer|events)$/.test(p)), "no Node built-ins reached as inputs");
  const src = fs.readFileSync("dist/agent.mjs", "utf8");
  assert.ok(!/\brequire\(/.test(src));
  assert.match(src, /export\s*\{[^}]*\bboot\b/);
  for (const pkg of ["@earendil-works/pi-durable", "@earendil-works/pi-ai", "@earendil-works/chord", "@a2ui/agent"]) {
    const bytes = Object.values(meta.outputs).flatMap(o => Object.entries(o.inputs)).filter(([p]) => p.includes(`node_modules/${pkg}/`)).reduce((n, [, i]) => n + i.bytesInOutput, 0);
    assert.ok(bytes > 0, `${pkg} is in the bundle`);
  }
  ```

  `test/boundary.test.mjs`: `decode(encode(v))` deep-equals `v` for `{b: new Uint8Array([0,255]), n: 2n**60n, s: "é", z: null}`, and `encode` drops `undefined`.

- [ ] **Step 2: Create the lockfile, then confirm the test fails.** Run `cd runtime-js && npm install --save-exact @earendil-works/pi-durable@1.6.0 @earendil-works/pi-ai@1.6.0 @earendil-works/chord@1.6.0 @a2ui/agent@0.2.1 && npm install --save-exact --save-dev esbuild@0.28.2 typescript@6.0.3 && npm test`. Expected: FAIL (`dist/agent.meta.json` missing). Later runs use `npm ci`.
- [ ] **Step 3: Write `build.mjs`.**
  - esbuild options: `bundle: true`, `format: "esm"`, `platform: "neutral"`, `mainFields: ["module", "main"]`, `conditions: ["import", "default"]`, `metafile: true`, `outfile: "dist/agent.mjs"` (or `dist/conformance.mjs`).
  - Write the metafile to `dist/<name>.meta.json`.
  - Alias every Node built-in that esbuild reports as unresolved to `src/node-shims/<name>.ts`. To find them, run the build once without aliases and read the errors. Record the final list in a comment at the top of `build.mjs`.
  - **Shim rule:** a function the bundle calls while modules load must be a harmless no-op. Every other export throws `new Error("node:<name> unavailable in PiDroid")` when called.
  - Scripts:
    - `"build": "node build.mjs"`
    - `"build:conformance": "node build.mjs --conformance"`
    - `"typecheck": "tsc --noEmit"`
    - `"test": "node --test test/"`
- [ ] **Step 4: Run it and confirm it passes.** Run `npm run typecheck && npm run build && npm test`. Expected: PASS.
- [ ] **Step 5: Build the workspace.** Declare the `test-hooks` feature and `[[test]]` entries described under Global Constraints. Run `cd core && cargo build --workspace`. Expected: OK.
- [ ] **Step 6: Commit.** Run `git add .gitignore core runtime-js && git commit -m "feat: workspace and Node-free Pi bundle"`.

### Task 2: Runtime actor with async host functions

**Files:**
- Create: `core/crates/pidroid-core/src/{boundary.rs,runtime/mod.rs,runtime/actor.rs,runtime/quickjs.rs}`, `runtime-js/src/{boundary.ts,host.ts}`
- Modify: `core/crates/pidroid-core/src/lib.rs`
- Test: `core/crates/pidroid-core/tests/runtime_basic.rs`

**Interfaces:**

```rust
pub struct RuntimeLimits { pub heap_bytes: usize, pub cpu_slice: std::time::Duration }
impl Default for RuntimeLimits { /* 256 MiB, 2 s */ }
#[derive(Debug, thiserror::Error)] pub enum RuntimeError { HeapExhausted, CpuBudgetExceeded, Poisoned, Js(String) }
pub type HostFn = Arc<dyn Fn(String) -> BoxFuture<'static, Result<String, String>> + Send + Sync>;
pub struct RuntimeHandle { /* Sender<Command> */ }
impl RuntimeHandle {
    pub fn spawn(limits: RuntimeLimits, host: HashMap<String, HostFn>) -> Result<Self, RuntimeError>;
    pub async fn load_module(&self, name: &str, source: String) -> Result<(), RuntimeError>;
    pub async fn call(&self, module: &str, export: &str, args_json: String) -> Result<String, RuntimeError>; // args_json: boundary-encoded JSON array, spread as arguments; result: boundary-encoded JSON
}
```

- `spawn` starts a dedicated OS thread that owns a current-thread tokio runtime, an `rquickjs::AsyncRuntime` and an `AsyncContext::full`.
- On that thread, `tokio::spawn(rt.drive())` keeps timers and host futures progressing between calls.
- Commands arrive over an `mpsc` channel. **Each `call` runs as its own task** on the actor thread (`tokio::task::spawn_local` inside a `LocalSet`), so several calls can be in flight; a long `submit` does not block other commands.
- When the runtime is poisoned (Task 3), every in-flight and later call returns `Err(RuntimeError::Poisoned)`.
- JS sees host functions as `globalThis.__host.<name>(json: string): Promise<string>`.
- `host.ts` exports `hostCall<T>(name: string, args: unknown): Promise<T>`, which uses `boundary.encode` and `boundary.decode`.
- A host `Err(msg)` rejects with `new Error(msg)`.

- [ ] **Step 1: Write the failing tests:**
  - `call_returns_json`: loading `export async function f(a, b){ return {x: a.n + b} }` and calling `call("m","f","[{\"n\":1},2]")` gives `{"x":3}`.
  - `host_fn_roundtrip`: a host `echo` returns its input unchanged. `await __host.echo('{"$b64":"AP8="}')` returns the same string. (Encoding itself is unit-tested in `runtime-js/test/boundary.test.mjs`.)
  - `concurrent_calls`: a call awaiting a 500 ms host `sleep` and a second, immediate call both complete; the second finishes first.
  - `host_fn_error_rejects`: a host function returning `Err("SqlError: x")` rejects in JS with message `"SqlError: x"`.
  - `timers_progress_between_calls`: one call schedules `setTimeout(() => globalThis.done = true, 50)` and returns. After 200 ms, a second call returns `globalThis.done === true`. This checks that the runtime is driven between calls. It needs the timer shim from Task 4, so mark it `#[ignore]` until Task 4 and remove the `#[ignore]` there.
- [ ] **Step 2: Run them and confirm they fail.** Run `cargo test -p pidroid-core --test runtime_basic`. Expected: FAIL to compile.
- [ ] **Step 3: Implement it.** `boundary.rs` handles `$b64` and `$bigint` with `serde_json::Value`. In JS, `boundary.ts` walks values and swaps in `Uint8Array` and `bigint`.
- [ ] **Step 4: Run them and confirm they pass.** Expected: PASS (one test ignored).
- [ ] **Step 5: Commit.** Run `git add core runtime-js && git commit -m "feat: QuickJS runtime actor with async JSON host calls"`.

### Task 3: Heap cap and CPU slice watchdog

**Files:**
- Modify: `core/crates/pidroid-core/src/runtime/{quickjs.rs,actor.rs}`
- Test: `core/crates/pidroid-core/tests/runtime_limits.rs`

**Interfaces:**
- `QuickJsRuntime` keeps an `Arc<AtomicU64>` slice-start timestamp. Every Rust→JS entry point resets it:
  - `call`;
  - host-promise resolution, done in the `HostFn` wrapper just before resolving;
  - timer callbacks;
  - `fetch_read` resolution.
- `set_interrupt_handler` returns `true` once `now − slice_start > cpu_slice`.
- After `HeapExhausted` or `CpuBudgetExceeded`, the actor sets a poisoned flag, and every later command returns `Err(RuntimeError::Poisoned)`. Callers must spawn a new runtime.

- [ ] **Step 1: Write the failing tests:**
  - `busy_loop_interrupted`: with `cpu_slice = 200ms`, `while(true){}` returns `CpuBudgetExceeded` within 1 s.
  - `heap_growth_capped`: with `heap_bytes = 32 MiB`, pushing 1 MiB strings in a loop returns `HeapExhausted`. The test process stays alive.
  - `host_wait_not_counted`: a host `sleep` of 500 ms under a 200 ms slice budget succeeds.
  - `poisoned_after_limit` (one test function): run a busy loop until `CpuBudgetExceeded`, then the next `call` on the same handle returns `Poisoned`.
- [ ] **Step 2: Run them and confirm they fail.** Expected: FAIL.
- [ ] **Step 3: Implement it.** Use `AsyncRuntime::set_memory_limit(heap_bytes).await` and `set_interrupt_handler(...)`. Map the QuickJS exceptions to variants: an "out of memory" `InternalError` becomes `HeapExhausted`, and "interrupted" becomes `CpuBudgetExceeded`.
- [ ] **Step 4: Run them and confirm they pass.** Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core && git commit -m "feat: runtime heap cap and per-slice CPU watchdog"`.

### Task 4: Web API globals

**Files:**
- Create: `core/crates/pidroid-core/src/shims/{mod.rs,globals.js,natives.rs}`
- Modify: `runtime/quickjs.rs` (calls `install_shims` before any module loads)
- Test: `core/crates/pidroid-core/tests/shims.rs`

**Interfaces:**
- `pub async fn install_shims<'js>(ctx: &rquickjs::Ctx<'js>) -> rquickjs::Result<()>`
- The shims are PiDroid's own. `llrt_modules` is not used: its only release depends on rquickjs ^0.11.
- `globals.js` defines the JS classes and calls natives exposed as `__native.*`:
  - `__native.now()`
  - `__native.randomFill(n)`
  - `__native.sha(alg, b64)` for SHA-256, SHA-384 and SHA-512
  - `__native.utf8Encode(s)`; `__native.utf8DecoderNew()` returns an id; `__native.utf8Decode(id, b64, stream)`; `__native.utf8DecoderFree(id)`
  - `__native.setTimer(ms)` returns `{id, promise}`; the promise resolves when the timer fires, and `globals.js` then runs the callback; `__native.clearTimer(id)`
  - `__native.urlParse(input, base)` and `__native.urlSerialize(parts)`, backed by the `url` crate
  - `__native.log(level, msg)`
- Globals provided:
  - `console` (log, info, warn, error and debug, routed to Rust `log`);
  - `setTimeout`, `clearTimeout`, `setInterval`, `clearInterval`, `queueMicrotask`;
  - `TextEncoder`, and `TextDecoder` with `{stream}`;
  - `URL` and `URLSearchParams` (natives backed by the `url` crate);
  - `Event`, `EventTarget`, `DOMException`;
  - `AbortController` and `AbortSignal`, including `AbortSignal.timeout` and `AbortSignal.any`;
  - `performance.now`;
  - `atob` and `btoa`;
  - `crypto.getRandomValues`, `crypto.randomUUID` and `crypto.subtle.digest`;
  - `structuredClone` (via a JSON-plus-tagged-values round trip, with `Date`, `Map`, `Set`, typed arrays and `ArrayBuffer` supported);
  - `globalThis.process = { env: {} }`. pi-ai reads `process.env` lazily, and an empty object keeps that from throwing.

- [ ] **Step 1: Write the failing tests.** Each runs a JS snippet through `call`:
  - **Timers:** `setTimeout` resolves after about 20 ms; `clearTimeout` cancels; `setInterval` at 20 ms fires at least twice in 70 ms. Remove the `#[ignore]` on Task 2's `timers_progress_between_calls`.
  - **Encoding:** `"héllo 🙂"` round-trips. A streaming decoder fed `[0xF0, 0x9F]` then `[0x99, 0x82]` yields `"🙂"`.
  - **URL:** `new URL("../b?x=1#h", "https://a.example/p/q").href === "https://a.example/b?x=1#h"`, and `URLSearchParams` round-trips.
  - **Abort:** an `abort` listener fires; `AbortSignal.timeout(20)` aborts with `reason.name === "TimeoutError"`; `AbortSignal.any([a, b])` aborts when `b` does.
  - **Crypto:**
    - `randomUUID()` matches `/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/`;
    - `getRandomValues` fills 16 bytes that are not all zero;
    - the hex of `subtle.digest("SHA-256", new TextEncoder().encode("abc"))` is `ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad`.
  - **Clone and microtasks:** `structuredClone({a:[1,{b:2}], d:new Date(0), m:new Map([[1,2]])})` deep-equals the input and is not the same object. `queueMicrotask` runs before a `setTimeout(…, 0)` callback.
  - **Base64:** `atob(btoa("hi")) === "hi"`.
  - **Discovery:** `bundle_boots_without_reference_errors` loads `dist/agent.mjs`. Import must not throw any `ReferenceError`. On failure, the test prints the missing global's name; add that shim and rerun.
- [ ] **Step 2: Run them and confirm they fail.** Expected: FAIL.
- [ ] **Step 3: Implement the shims.**
- [ ] **Step 4: Run them and confirm they pass.** Expected: PASS, with no ignored tests.
- [ ] **Step 5: Commit.** Run `git add core && git commit -m "feat: Web API globals for the agent runtime"`.

### Task 5: Scripted streaming test server

**Files:**
- Create: `core/crates/test-support/{Cargo.toml,src/lib.rs}`
- Test: `core/crates/test-support/src/lib.rs` (`#[cfg(test)]`)

**Interfaces:**

```rust
pub enum Step { Status(u16), Header(&'static str, String), Chunk(Vec<u8>), Sleep(std::time::Duration), Redirect(u16, String), End }
pub struct ScriptedServer;
impl ScriptedServer {
    pub async fn start(routes: Vec<(&'static str /*path*/, Vec<Vec<Step>> /* script per request number */)>) -> Self;
    pub fn origin(&self) -> String;            // e.g. "http://127.0.0.1:PORT"
    pub fn requests(&self) -> Vec<Recorded>;   // method, path, headers (lowercased names), body bytes
}
```

- The server is built on `hyper` 1 with HTTP/1.1 chunked transfer encoding.
- Each `Chunk` is written and flushed on its own, so chunk boundaries are exactly as scripted.
- The request with index `n` (0-based) on a path runs `scripts[min(n, len-1)]`.
- Routes match on the path only, ignoring the query string (the Anthropic SDK posts to `/v1/messages?beta=true`).
- Without `Status` or `Header` steps, a response is `200` with `content-type: text/event-stream`.

- [ ] **Step 1: Write the failing test.** `chunks_and_pauses_are_exact` scripts `Chunk(b"ab")`, then `Sleep(300ms)`, then `Chunk(b"cd")`, then `End`. A raw `tokio` TCP client reads `"ab"` within 100 ms and `"cd"` no earlier than 300 ms later.
- [ ] **Step 2: Run it and confirm it fails.** Run `cargo test -p test-support`. Expected: FAIL.
- [ ] **Step 3: Implement the server.**
- [ ] **Step 4: Run it and confirm it passes.** Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core && git commit -m "test: scripted chunked HTTP server"`.

### Task 6: Allowlist-backed `fetch` with secret binding

**Files:**
- Create: `core/crates/pidroid-core/src/egress/{mod.rs,secrets.rs}`
- Modify: `shims/globals.js` (adds the `fetch`, `Headers`, `Request`, `Response` and `ReadableStream` classes) and `shims/mod.rs`
- Test: `core/crates/pidroid-core/tests/egress.rs` (dev-dependency `test-support`)

**Interfaces:**

```rust
pub struct SecretBinding { pub name: String, pub origins: Vec<String>, pub header: String, pub prefix: String }
pub struct EgressConfig {
    pub allowed_origins: Vec<String>,                 // normalized "scheme://host[:port]", default ports dropped
    pub bindings: Vec<(SecretBinding, String /*secret value*/)>,
    pub origin_rewrites: Vec<(String, String)>,       // test-only: real origin -> mock origin, applied after all checks
}
pub struct Egress; impl Egress { pub fn new(cfg: EgressConfig) -> Self; pub fn host_fns(self: Arc<Self>) -> HashMap<String, HostFn>; }
```

Host functions:

| Function | Arguments | Result |
|---|---|---|
| `fetch_open` | `{method, url, headers: [[name, value]], body: {$b64} \| null}` | `{id, status, statusText, url, headers: [[name, value]]}` |
| `fetch_read` | `{id}` | `{done, chunk: {$b64} \| null}` |
| `fetch_abort` | `{id}` | `{}` |

Behavior:

- **Response body:** `Response.body` is a `ReadableStream<Uint8Array>` that pulls with `fetch_read`.
- **Abort:** `fetch` honors `signal`, rejecting with a `DOMException` named `"AbortError"` and calling `fetch_abort`.
- **Redirects:** `reqwest` runs with `redirect::Policy::none()`. Rust follows up to 10 redirects itself. On every hop it re-checks the allowlist, re-scans for placeholders, and **removes any header that carried a substituted secret** when the hop's origin is not in that binding's origins.
- **Origin rewrites** apply only at connect time, so every policy check sees the real origin.
- **Redirect methods:** 303 becomes `GET` with no body; 301 and 302 turn `POST` into `GET` with no body; 307 and 308 keep the method and body.
- **TLS:** `Egress::new` installs the ring provider with `rustls::crypto::ring::default_provider().install_default()`, ignoring the error if one is already installed.
- **Proxy:** the client uses `.no_proxy()`. In Phase 0, requests reach only mock servers or, on device, the real API directly.

- [ ] **Step 1: Write the failing tests.** All use `ScriptedServer`:
  - `json_ok`: GET returns `{"ok":true}`, and `res.json()` matches.
  - `chunks_intact` *(Review Focus 5)*: script `Chunk([0xF0,0x9F])`, then `Chunk([0x99,0x82])`, then `Chunk((0u8..=255).collect())`. The JS concatenation of `body` reads equals all 260 bytes. `new TextDecoder().decode(first4)` is `"🙂"`.
  - `header_substituted`: JS sends `X-Api-Key: pidroid-secret:anthropic` to an origin bound to `anthropic`. The recorded header `x-api-key` equals `test-key`.
  - `prefix_applied`: a binding with `header: "authorization"`, `prefix: "Bearer "`; JS sends `Authorization: Bearer pidroid-secret:anthropic`, and the recorded value is `Bearer test-key`.
  - `placeholder_in_body_refused`, `placeholder_in_url_refused` and `placeholder_to_unbound_origin_refused` *(Review Focus 2)*: each rejects with a message starting `PlaceholderMisuse:`, and `requests()` is empty.
  - `redirect_strips_secret` *(Review Focus 2)*: a bound origin answers `302` to a second origin that is allowed but not bound. The recorded request at the second origin has no `x-api-key`.
  - `origin_not_allowed`: rejects with `OriginNotAllowed:`.
  - `abort_cancels`: `AbortController.abort()` mid-stream rejects with `name === "AbortError"`.
- [ ] **Step 2: Run them and confirm they fail.** Expected: FAIL.
- [ ] **Step 3: Implement it.** `secrets.rs` exports `fn check_and_substitute(req: &mut PreparedRequest, bindings: &[(SecretBinding, String)]) -> Result<(), EgressError>`, which applies the Global Constraints rule exactly.
- [ ] **Step 4: Run them and confirm they pass.** Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core && git commit -m "feat: allowlist-backed fetch with header-only secret binding"`.

### Task 7: Locked-down SQLite and Durable storage conformance

**Files:**
- Create: `core/crates/pidroid-core/src/storage/{mod.rs,authorizer.rs}`, `runtime-js/src/{storage.ts,conformance.ts}`
- Test: `core/crates/pidroid-core/tests/{storage_facade.rs,storage_conformance.rs}`

**Interfaces:**
- Rust: `pub struct SqliteHost; impl SqliteHost { pub fn new(dir: PathBuf) -> Self; pub fn host_fns(self: Arc<Self>) -> HashMap<String, HostFn>; }`
  - Each handle is a `rusqlite::Connection` behind a `Mutex`, used through `tokio::task::spawn_blocking`.
  - Errors: `SQLITE_AUTH` maps to `SqlDenied:`, every other SQLite error to `SqlError:`.
  - Rows go to JS as objects keyed by column name. Values use the boundary encoding: `INTEGER` outside ±2^53 becomes `$bigint`, and `BLOB` becomes `$b64`.

Host functions:

| Function | Arguments | Result |
|---|---|---|
| `sql_open` | `{name}` | `{handle}`. `name` matches `^[a-z0-9_-]{1,64}\.db$` and becomes a file in `dir`. |
| `sql_exec` | `{handle, sql}` | `{}` |
| `sql_run` | `{handle, sql, params}` | `{}` |
| `sql_run_counted` | `{handle, sql, params}` | `{changes}` |
| `sql_get` | `{handle, sql, params}` | `{row \| null}` |
| `sql_all` | `{handle, sql, params}` | `{rows}` |
| `sql_begin` | `{handle}` | `{}` (runs `BEGIN IMMEDIATE`) |
| `sql_commit` | `{handle}` | `{}` |
| `sql_rollback` | `{handle}` | `{}` |
| `sql_close` | `{handle}` | `{}` |

- TS: `export async function hostSqliteDatabase(name: string): Promise<SqliteDatabase>` (type from `@earendil-works/chord/sqlite`).
  - `transaction(cb)` takes an internal queue lock, runs `sql_begin`, calls `cb` with a `SqliteExecutor` bound to the same handle, then runs `sql_commit`, or `sql_rollback` if `cb` rejects.
  - If rollback fails, it rejects with `AggregateError([cbError, rollbackError])`.
  - Other calls wait for the lock.
- TS: `export async function runStorageConformance(): Promise<{passed: number; failed: {name: string; error: string}[]}>`, in `conformance.ts`.
  - It uses `createStorageConformance` from `@earendil-works/pi-durable/testing`.
  - `assertions` is a hand-written object with the same semantics as pi-durable's own `createExpectAssertions` adapter (`testing/assertions.js`):
    - `ok(v)`: `v` is truthy;
    - `strictEqual(a, e)`: `Object.is(a, e)`;
    - `deepEqual(a, e)`: Jest `toEqual`: recursive equality; `Uint8Array` compared bytewise; `bigint`, `Date`, `Map` and `Set` by value; `undefined`-valued properties ignored;
    - `partialDeepEqual(a, e)`: Jest `toMatchObject`: every property of `e` matches recursively in `a`; arrays must have equal length and match element by element;
    - `greaterThan(a, e)`: `a > e`;
    - `rejects(op, s)`: `op` rejects, and the error's `message` includes `s`.
  - `withStorage = async use => { const db = await hostSqliteDatabase(\`case-${crypto.randomUUID()}.db\`); const s = await SqliteStorage.open(db); try { await use(s); } finally { await s.close(BACKGROUND_CONTEXT).catch(() => {}); } }`
  - It runs each case's `run()` sequentially, each raced against a 30 s timer (storage cases have no `timeoutMs` of their own); a timeout counts as a failure.

- [ ] **Step 1: Write the failing facade tests** *(Review Focus 1)*:
  - `attach_denied`: `ATTACH DATABASE 'x.db' AS x` gives `SqlDenied:`, and `x.db` does not exist.
  - `vacuum_into_denied`: `VACUUM INTO 'y.db'` gives `SqlDenied:`, and `y.db` does not exist.
  - `load_extension_denied`: `SELECT load_extension('z')` gives `SqlDenied:`.
  - `pragma_rules`: `PRAGMA journal_mode=DELETE` gives `SqlDenied:`; `PRAGMA user_version` and `PRAGMA user_version=3` succeed.
  - `wal_normal_set`: after `sql_open`, a direct `rusqlite` check of the same file reads `journal_mode` `wal`. `synchronous` is checked on the connection inside `SqliteHost`, before the authorizer, through a test-only accessor.
  - `name_validated`: `sql_open {name:"../x.db"}` gives `BadHandle:`.
  - `values_roundtrip`: inserting and selecting `2^60` (bigint), a blob `[0,255]`, `null` and `"é"` returns them unchanged.
- [ ] **Step 2: Write the failing conformance test.** `storage_conformance.rs` reads `runtime-js/dist/conformance.mjs` from disk and loads it into a `RuntimeHandle` along with `SqliteHost` host functions over a temp dir, calls `runStorageConformance`, and asserts that `failed` is empty, printing each failure.
- [ ] **Step 3: Run them and confirm they fail.** Run `cd runtime-js && npm run build:conformance && cd ../core && cargo test -p pidroid-core --test storage_facade --test storage_conformance`. Expected: FAIL.
- [ ] **Step 4: Implement it.** If conformance needs a denied pragma, add it to the allowlist, comment why, and record it for the report.
- [ ] **Step 5: Run them and confirm they pass.** Expected: PASS, with no conformance failures.
- [ ] **Step 6: Commit.** Run `git add core runtime-js && git commit -m "feat: locked-down SQLite facade passing Durable storage conformance"`.

### Task 8: Headless Anthropic turn

**Files:**
- Create: `core/crates/pidroid-core/src/agent.rs`, `core/crates/pidroid-core/tests/fixtures/anthropic_hello.sse`
- Modify: `runtime-js/src/harness-adapter.ts`, `core/crates/pidroid-cli/src/main.rs`
- Test: `core/crates/pidroid-core/tests/turn.rs`

**Interfaces (TS, in `harness-adapter.ts`):**

```ts
export type BootConfig = { dbName: string; modelId: string };   // modelId "claude-haiku-5-5"
export async function boot(cfg: BootConfig): Promise<void>;
export async function submit(text: string, requestId: string): Promise<void>;   // root.submit({type:"input", content: text, requestId}, BACKGROUND_CONTEXT), then .wait(BACKGROUND_CONTEXT); status "unanswered" throws Error(`Unanswered: ${reason}`)
export async function resume(): Promise<void>;                                  // harness.resume(); await harness.waitForIdle(ctx)
export async function transcript(): Promise<{ role: "user" | "assistant"; text: string }[]>;
export async function restartCount(): Promise<number>;                          // highest `restarts` among task_interrupted reports captured since boot
```

**What `boot` does:**

```ts
const models = createModels({ authContext: { env: async n => (n === "ANTHROPIC_API_KEY" ? "pidroid-secret:anthropic" : undefined), fileExists: async () => false } });
models.setProvider(anthropicProvider());
const storage = await SqliteStorage.open(await hostSqliteDatabase(cfg.dbName));
harness = await Harness.open(storage, { models, registry: createRegistry(), settings: { retry: { baseDelayMs: 100 } }, onReport: r => reports.push(r) }, BACKGROUND_CONTEXT);
root = await harness.root(BACKGROUND_CONTEXT, { agent: { model: { provider: "anthropic", modelId: cfg.modelId } } });
```

- The placeholder doesn't contain `sk-ant-oat`, so pi-ai treats it as an API key and sends it as `x-api-key`. This was checked in pi-ai's `api/anthropic-messages.js`.
- `transcript()` pages `root.entries({ order: "ascending" }, 100, cursor, BACKGROUND_CONTEXT)` until `next` is empty. It keeps entries where `UserEntry.is(e)`, plus entries where `AssistantEntry.is(e)` and `e.model[0].stopReason` is neither `"aborted"` nor `"error"`, and concatenates their text blocks.
- `restartCount()` reads `restarts` from reports with `kind === "task_interrupted"`. Durable clears `TaskRecord.restarts` once a task progresses or finishes, so the reports are the reliable source; they are emitted when `Harness.open` recovers interrupted tasks.

**Interfaces (Rust):**

```rust
pub struct AgentConfig { pub data_dir: PathBuf, pub api_key: String, pub anthropic_origin_rewrite: Option<String>, pub limits: RuntimeLimits }
pub struct Agent; impl Agent {
    pub async fn start(cfg: AgentConfig) -> Result<Self, AgentError>;   // AgentError::MissingApiKey if api_key is empty
    pub async fn submit(&self, text: &str, request_id: &str) -> Result<(), AgentError>;
    pub async fn resume(&self) -> Result<(), AgentError>;
    pub async fn transcript(&self) -> Result<Vec<(String, String)>, AgentError>;
    pub async fn restart_count(&self) -> Result<u32, AgentError>;
}
```

- `start` wires up:
  - `Egress` with `allowed_origins ["https://api.anthropic.com"]` and the Anthropic binding;
  - `origin_rewrites [("https://api.anthropic.com", rewrite)]` when `anthropic_origin_rewrite` is set;
  - `SqliteHost` on `data_dir`;
  - the bundle `dist/agent.mjs`, loaded with `include_str!` through `build.rs`. `build.rs` fails with "run `npm run build` in runtime-js first" if the file is missing.
- CLI: `pidroid-cli --data <dir> [--origin-rewrite <url>] turn <text>` and `pidroid-cli --data <dir> [--origin-rewrite <url>] resume`. The key comes from `ANTHROPIC_API_KEY`. Both commands print `transcript()` as JSON lines.

**Fixture `anthropic_hello.sse`:** these Anthropic Messages streaming events, in order, each written as `event: <type>\ndata: <json>\n\n`:

1. `message_start`: id `msg_1`, model `claude-haiku-5-5`, usage `input_tokens 10`.
2. `content_block_start`: index 0, type `text`.
3. Two `content_block_delta` events with text deltas `"Hello"` and `" there."`.
4. `content_block_stop`.
5. `message_delta`: `stop_reason "end_turn"`, `output_tokens 3`.
6. `message_stop`.

- [ ] **Step 1: Write the failing tests:**
  - `turn_completes`: `ScriptedServer` serves the fixture on `/v1/messages`, split into one `Chunk` per event. `submit("hello","r1")` succeeds. `transcript()` equals `[("user","hello"),("assistant","Hello there.")]`. The recorded `x-api-key` equals `test-key`.
  - `submit_idempotent`: submitting `"hello"` with `requestId "r1"` twice yields one user entry.
  - `missing_key`: `Agent::start` with `api_key ""` returns `MissingApiKey`.
- [ ] **Step 2: Run them and confirm they fail.** Expected: FAIL.
- [ ] **Step 3: Implement it.**
- [ ] **Step 4: Run them and confirm they pass.** Expected: PASS.
- [ ] **Step 5: Commit.** Run `git add core runtime-js && git commit -m "feat: headless Anthropic turn through Pi Durable"`.

### Task 9: Kill mid-stream and resume

**Files:**
- Create: `core/crates/pidroid-cli/tests/kill_resume.rs`
- Modify: `core/crates/pidroid-core/src/agent.rs` (adds the test hook below)

**Interfaces:**
- `Agent::debug_poison_runtime(&self)` is compiled only with `feature = "test-hooks"`. It forces `CpuBudgetExceeded` by running `while(true){}`.
- `Agent` holds its parts in a `tokio::sync::RwLock<Parts>` (`RuntimeHandle`, `SqliteHost`, `Egress`). After any `Poisoned` result it drops all three: the old connections close, rolling back any open transaction, and in-flight egress requests are aborted. It then builds fresh ones over the same `data_dir` and calls `boot()` again. The in-flight caller gets `AgentError::RuntimeRestarted`.

- [ ] **Step 1: Write the failing test** `killed_mid_stream_resumes_once` *(Review Focus 3)*:
  1. `ScriptedServer` script for request 0: the events up to and including the first text delta (`"Hello"`), then `Sleep(10s)`. Script for request 1 onward: the full fixture.
  2. Spawn `env!("CARGO_BIN_EXE_pidroid-cli")` with `ANTHROPIC_API_KEY=test-key` and arguments `--data <tempdir> --origin-rewrite <server origin> turn hello`.
  3. Wait until `requests().len() == 1` **and** 1.5 s have passed. That is longer than Durable's 1000 ms `persistWithinMs`, so the partial stream is committed.
  4. `SIGKILL` the child.
  5. Run `pidroid-cli --data <tempdir> --origin-rewrite <server origin> resume`, with a 60 s timeout.
  6. Assert the transcript is exactly `[("user","hello"),("assistant","Hello there.")]`.
- [ ] **Step 2: Write the restart probe** `runtime_restart_counts`, in `core/crates/pidroid-core/tests/turn.rs`:
  1. Start a turn against a script that stalls.
  2. Call `debug_poison_runtime`.
  3. After the reboot (which runs `Harness.open` and so recovers the interrupted task), read `restart_count()` **before** calling `resume()`.
  4. Print `RESTART_PROBE=<n>` without asserting on it. A value of 1 or more means a runtime discard counts like a process death. This answers the open question in spec §14.
- [ ] **Step 3: Run them and confirm the kill test fails.** Expected: FAIL (`debug_poison_runtime` and the runtime swap don't exist yet; the kill test fails if resume doesn't complete the turn).
- [ ] **Step 4: Implement it.**
- [ ] **Step 5: Run them and confirm they pass.** Expected: PASS. Record the printed `RESTART_PROBE` value.
- [ ] **Step 6: Commit.** Run `git add core && git commit -m "test: kill mid-stream and resume; restart-count probe"`.

### Task 10: `Intl` audit

**Files:**
- Create: `runtime-js/scripts/intl-audit.mjs`, `core/crates/pidroid-core/tests/intl.rs`, and `runtime-js/src/intl-polyfill.ts` only if needed
- Modify: `runtime-js/package.json` (adds `"intl-audit": "node scripts/intl-audit.mjs"`) and `src/entry.ts` (imports the polyfill first, only if one was created)

**Interfaces:**
- `npm run intl-audit` writes `dist/intl-usage.json`: `{ "members": { "<name>": <count> } }`. It counts:
  - `Intl.<Member>` and `Intl[`;
  - `.toLocaleString(`, `.toLocaleDateString(`, `.toLocaleTimeString(`, `.localeCompare(`, `.toLocaleUpperCase(`, `.toLocaleLowerCase(`;
  - `new Intl.`.

  It covers `dist/agent.mjs`, which includes pi-durable, pi-ai and `@a2ui/agent`.

- [ ] **Step 1: Write the failing test.** `intl_members_work` reads `dist/intl-usage.json`. For each member, it runs one smoke call in a fresh runtime with the bundle loaded:
  - `new Intl.NumberFormat("en-US").format(1234.5)`
  - `new Date(0).toLocaleString("en-US")`
  - `"a".localeCompare("b")`
  - every other listed member gets the matching minimal call: construct it with `"en-US"` and call its main method (`format`, `compare`, `select`, `segment`) with one obvious input.

  Each must return a non-empty string or number without throwing.
- [ ] **Step 2: Run the audit and the test.** Expected: FAIL for any unsupported member.
- [ ] **Step 3: Write `src/intl-polyfill.ts`** for each failing member, with minimal en-US-only implementations, imported first in `entry.ts`.
  - The **V8 trigger** is a member whose callers in the bundle pass a locale argument other than `"en-US"` or `undefined`, or whose polyfill would be larger than 50 KB minified. Record it instead of polyfilling it.
- [ ] **Step 4: Run it and confirm it passes.** Expected: PASS, or a recorded V8 trigger.
- [ ] **Step 5: Commit.** Run `git add runtime-js core && git commit -m "feat: Intl audit and en-US polyfills"`.

### Task 11: Android build and on-device runs

**Files:**
- Create: `android/spike-app/**` (as listed) and `core/crates/pidroid-core/src/jni.rs`
- Modify: `core/crates/pidroid-core/src/lib.rs` (adds `#[cfg(target_os = "android")] mod jni;`)

**Interfaces:**
- JNI functions on Kotlin `app.pidroid.spike.Native`. Each owns a multi-thread tokio runtime created once in a `OnceLock`:
  - `external fun runSpike(dataDir: String, mockOrigin: String?, apiKey: String): String`. It returns JSON `{bootMs: number[], turnOverheadMs: number[], turnOk: boolean, killResumeOk: boolean}`.
  - `external fun runStorageConformance(dataDir: String, conformanceSource: String): String`. Kotlin reads `assets/conformance.mjs` and passes its text. It returns the JSON from `runStorageConformance`.
- `bootMs` comes from 5 **cold** boots. Each one creates a new `Agent` and measures until `start` returns, with nothing cached between boots.
- `turnOverheadMs` comes from 10 turns in one conversation against the in-app mock serving the fixture with no sleeps. It is reported as total wall time per turn. The mock's own serving time is logged separately by Kotlin as `mockMs` with tag `PidroidSpike`, and the report subtracts the median `mockMs`.
- `killResumeOk` is an in-process variant: the runtime is poisoned mid-turn via `debug_poison_runtime` (built with feature `test-hooks`), then the turn is resumed.
- `MainActivity` runs both functions on a background thread and logs each result to logcat with tag `PidroidSpike`.
- The in-app mock is a minimal HTTP/1.1 server on `127.0.0.1` in Kotlin, using `java.net.ServerSocket`, with no dependency. It serves `assets/anthropic_hello.sse` one event per flush. In **stall mode** (used for `killResumeOk`) its first request stops for 10 s after the first text delta.
- `lib.rs` initializes `android_logger` once on the first JNI call.

- [ ] **Step 1: Cross-compile.** From the repository root, run `cargo ndk --manifest-path core/Cargo.toml -t arm64-v8a -t x86_64 -o android/spike-app/app/src/main/jniLibs build --release -p pidroid-core --features test-hooks`. Expected: `libpidroid_core.so` for both ABIs.
- [ ] **Step 2: Build and install on an emulator.** Use an x86_64 image at the latest API level: run `./gradlew installDebug`, launch the app, then `adb logcat -s PidroidSpike`. Expected: `turnOk` and `killResumeOk` are `true`, and conformance has no failures.
- [ ] **Step 3 (owner-run): Run on a Pixel 10 Pro.** Install the same APK and capture the logcat lines. Expected: the same functional results, plus the boot and overhead numbers.
- [ ] **Step 4 (owner-run, required for the gate): Make one real cloud turn.** Call `runSpike` with `mockOrigin = null` and a real API key. Expected: `turnOk`. If this step isn't run, the report records that the turn gate was shown only against a mock.
- [ ] **Step 5: Commit.** Run `git add android core && git commit -m "feat: Android spike app and on-device runs"`.

### Task 12: Spike report

**Files:**
- Create: `docs/superpowers/spikes/2026-11-24-spike-0.1-js-host.md`
- Modify: `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md` (§14 open-questions table)

- [ ] **Step 1: Write the report.** Include:
  - a table with one row per §11 Phase 0 gate (storage conformance; turn plus kill/resume; `Intl`), giving the Linux result, emulator result, device result and the fallback taken;
  - the performance guidelines: boot median and max against 300 ms, and turn-overhead median and max against 50 ms, measured from source with no bytecode. Note any miss as **for the project owner to decide** (OD-18);
  - the pragma allowlist additions;
  - the `RESTART_PROBE` value;
  - the Deferred to Phase 1 list (Global Constraints);
  - **the decision:**
    - **QuickJS-ng confirmed**;
    - or **V8 fallback triggered**, which happens only on the `Intl` trigger from Task 10;
    - or **adapter fixes needed** (name the failing gate).
- [ ] **Step 2: Update spec §14.** In the **Open questions** table, replace the row "Does a runtime discard-and-reopen count toward Durable's `restartLimit`…" with the probe result.
- [ ] **Step 3: Commit.** Run `git add docs && git commit -m "docs: spike 0.1 report and engine decision"`.

---

## Later plans

These are written after this spike's report:

- **Phase 1 (foundation):**
  - the broker and approvals;
  - the full `ExecutionEnv` and env conformance;
  - the Flutter shell;
  - the foreground service and waker;
  - the v1 built-ins.
- **Phase 2:** extensions and code execution.
- **Phase 3:** on-device models.
- **Phase 4:** release readiness.
