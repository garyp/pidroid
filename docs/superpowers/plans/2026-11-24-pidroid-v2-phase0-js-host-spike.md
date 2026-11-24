# PiDroid v2 Phase 0 (Spike 0.1: JS Host) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Prove that Pi Durable runs inside a QuickJS runtime owned by a Rust core, on Linux and on a Pixel 10 Pro. Measure the result against the spike 0.1 gates, and leave behind the code the Phase 1 foundation builds on.

**Architecture:**

- A Rust workspace (`core/`) holds:
  - `pidroid-core`, a library containing:
    - an `AgentRuntime` trait;
    - its QuickJS implementation (`rquickjs`);
    - Web API shims written in Rust;
    - a minimal broker-backed `fetch`;
    - a locked-down SQLite facade;
    - a VFS-backed `ExecutionEnv`.
  - `pidroid-cli`, a binary that drives a headless agent turn.
- A TypeScript package (`runtime-js/`) is bundled at build time into one ESM file. It contains Pi Durable, pi-ai and PiDroid's `harness-adapter`, with Node built-ins aliased to shims.
- On Android, a minimal Kotlin app loads the same core over JNI to take the device measurements.

**Tech Stack:**

- Rust (stable): `rquickjs` 0.14, `rusqlite` 0.43 (bundled SQLite), `reqwest` (rustls), `tokio`, `wiremock` (tests).
- TypeScript: `esbuild` (bundling); `@earendil-works/pi-durable`, `@earendil-works/pi-ai` and `@earendil-works/pi-codemode` 1.6.0.
- Android: `cargo-ndk`, Kotlin.

**Spec:** [`docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md`](../specs/2026-11-24-pidroid-v2-architecture-design.md). Sections used:

- §6.3 (interfaces), §7.2 (agent runtime), §7.3 (secrets, egress), §7.4 (storage);
- §11, "Phase 0";
- §14 (open questions).

**Owner decisions:** [`docs/superpowers/decisions/2026-11-24-pidroid-v2-owner-decisions.md`](../decisions/2026-11-24-pidroid-v2-owner-decisions.md). This plan relies on OD-13, OD-18, OD-20, OD-25 and OD-30.

## Global Constraints

- **Pins:** `@earendil-works/pi-durable`, `@earendil-works/pi-ai` and `@earendil-works/pi-codemode` are pinned to exactly `1.6.0`, with no `^` or `~`.
- **No Node at runtime:**
  - The bundle must contain no `node:` imports and no `require(` calls.
  - Node built-ins are aliased to PiDroid shims at bundle time (spec §7.2).
- **Untrusted runtime:**
  - The agent runtime is untrusted (OD-13).
  - Every host function receives only JSON-serializable arguments; no shared objects cross the boundary (spec §6.3 `AgentRuntime`).
- **Secrets:**
  - Secrets never enter JS. The runtime sees only placeholders of the form `pidroid-secret:<name>`.
  - Rust substitutes a placeholder only in its binding's header, toward its binding's origins (spec §7.3).
  - A placeholder found anywhere else is refused.
- **v1 provider:** Anthropic, with an API key (OD-30). For the binding, the header is `x-api-key`, with no prefix, and the origin is `https://api.anthropic.com`.
- **SQLite:**
  - WAL, `synchronous=NORMAL`.
  - Each facade connection opens exactly one file.
  - The authorizer denies `ATTACH`, `DETACH`, `VACUUM INTO` and `load_extension`, and every pragma not on the allowlist (spec §7.4).
- **Performance guidelines** (OD-18, not hard gates): Rust core plus agent runtime ready within 300 ms on a Pixel 10 Pro; in-process runtime overhead per turn under 50 ms, excluding model time.
- **Devices:** Pixel 10 Pro or newer, on the latest Android only (OD-5).

## Review Focus

1. **SQL from JS tries `ATTACH` or `VACUUM INTO` another file.** The facade must refuse it and leave other files untouched. Test: Task 6.
2. **A placeholder appears in a request body or URL, or goes to an unbound origin.** The request must be refused before any bytes are sent. Test: Task 5.
3. **The process is killed while a model response is streaming.** After restart the turn completes once, with no duplicated assistant entry. Test: Task 9.
4. **A runaway script (an infinite loop or heap growth).** The runtime is interrupted, with an error naming the cause; the host must not hang or abort. Test: Task 3.
5. **A response with binary or chunked data and multi-byte UTF-8 split across chunks.** It must stream through `fetch` intact. Test: Task 5.

---

## File structure

```text
core/
  Cargo.toml                      # workspace
  crates/pidroid-core/
    Cargo.toml
    src/lib.rs                    # re-exports
    src/runtime/mod.rs            # AgentRuntime trait, RuntimeError, RuntimeLimits
    src/runtime/quickjs.rs        # QuickJsRuntime
    src/runtime/host.rs           # host-function registry (JSON in/out, async)
    src/shims/mod.rs              # installs all Web API shims
    src/shims/{timers,encoding,url,abort,crypto,clone}.rs
    src/egress/mod.rs             # Egress: fetch backend, origin allowlist
    src/egress/secrets.rs         # SecretBinding, placeholder substitution
    src/shims/fetch.rs            # JS fetch/Response/ReadableStream over Egress
    src/storage/facade.rs         # SqliteFacade + authorizer
    src/vfs/mod.rs                # Vfs (single mount, canonicalization)
    src/agent.rs                  # Agent: boots bundle, open/submit/resume
    tests/*.rs                    # integration tests
  crates/pidroid-cli/src/main.rs
runtime-js/
  package.json                    # exact pins
  build.mjs                       # esbuild bundle → dist/agent.mjs
  src/harness-adapter.ts          # the app's only Durable call site
  src/storage.ts                  # SqliteDatabase over host functions
  src/env.ts                      # ExecutionEnv over host functions
  src/node-shims/*.ts             # aliases for node:* imports
  src/test-runner.ts              # minimal describe/it + @vitest/expect, for conformance
android/spike-app/                # minimal Kotlin app, JNI into pidroid-core
docs/superpowers/spikes/2026-11-24-spike-0.1-js-host.md   # results
```

---

### Task 1: Workspace scaffold and the JS bundle

**Files:**
- Create: `core/Cargo.toml`, `core/crates/pidroid-core/{Cargo.toml,src/lib.rs}`, `core/crates/pidroid-cli/{Cargo.toml,src/main.rs}`
- Create: `runtime-js/package.json`, `runtime-js/build.mjs`, `runtime-js/src/harness-adapter.ts`, `runtime-js/src/node-shims/*.ts`
- Create: `.gitignore` entries `core/target/`, `runtime-js/node_modules/`, `runtime-js/dist/`
- Test: `runtime-js/test/bundle.test.mjs`

**Interfaces:**
- Produces: `runtime-js/dist/agent.mjs`, a single ESM file that exports `boot(config: BootConfig): Promise<void>`. `BootConfig` is defined in Task 8. Here, `boot` is a stub that returns.
- Produces: `npm run build` (from `runtime-js/`), which writes `dist/agent.mjs`.

- [ ] **Step 1: Write the failing test.** `runtime-js/test/bundle.test.mjs` uses `node:test`. It reads `dist/agent.mjs` and asserts:

  ```js
  assert.ok(!/from\s+["']node:/.test(src), "no node: imports");
  assert.ok(!/\brequire\(/.test(src), "no require()");
  assert.match(src, /export\s*\{[^}]*\bboot\b/);
  ```

- [ ] **Step 2: Run it and confirm it fails.** Run `cd runtime-js && npm test`. Expected: FAIL (ENOENT, `dist/agent.mjs` missing).
- [ ] **Step 3: Implement the build in `build.mjs`.**
  - esbuild settings: `bundle`, `format: "esm"`, `platform: "neutral"`, `mainFields: ["module","main"]`, `conditions: ["import","default"]`.
  - Alias every `node:*` and bare Node built-in that the dependency graph imports to `src/node-shims/<name>.ts`. To find them, run esbuild with `logLevel: "error"` and read the unresolved list.
  - Each shim throws `new Error("node:<name> unavailable in PiDroid")` from any function the bundle actually calls at module load. Functions not called at load are exported but throw only when called.
  - Install exact pins (Global Constraints) plus `esbuild` and `@vitest/expect` as devDependencies.
- [ ] **Step 4: Run it and confirm it passes.** Run `npm run build && npm test`. Expected: PASS.
- [ ] **Step 5: Create the Rust workspace and check it builds.** Create the workspace with the two crates (lib plus bin, empty `main`), then run `cd core && cargo build`. Expected: OK.
- [ ] **Step 6: Commit.** Run `git add core runtime-js .gitignore && git commit -m "feat: workspace scaffold and Node-free JS bundle"`.

### Task 2: `AgentRuntime` trait and QuickJS runtime with host functions

**Files:**
- Create: `core/crates/pidroid-core/src/runtime/{mod.rs,quickjs.rs,host.rs}`
- Test: `core/crates/pidroid-core/tests/runtime_basic.rs`

**Interfaces:**
- Produces:
  ```rust
  pub struct RuntimeLimits { pub heap_bytes: usize, pub cpu_budget: std::time::Duration }
  pub enum RuntimeError { HeapExhausted, CpuBudgetExceeded, Js(String), Host(String) }
  #[async_trait] pub trait AgentRuntime: Send {
      async fn load_module(&mut self, name: &str, source: &str) -> Result<(), RuntimeError>;
      async fn call(&mut self, module: &str, export: &str, args_json: &str) -> Result<String, RuntimeError>; // JSON in/out, awaits returned promise
  }
  pub type HostFn = Arc<dyn Fn(String) -> BoxFuture<'static, Result<String, String>> + Send + Sync>;
  pub struct QuickJsRuntime; impl QuickJsRuntime {
      pub fn new(limits: RuntimeLimits, host: HashMap<String, HostFn>) -> Result<Self, RuntimeError>;
  }
  ```
- Host functions are exposed to JS as `globalThis.__host.<name>(json: string): Promise<string>`. Rejections carry the host error string.

- [ ] **Step 1: Write the failing tests:**
  - `call_returns_json`: load `export async function f(a){ return {x: a.n + 1} }`, then `call("m","f","{\"n\":1}")` returns `{"x":2}`.
  - `host_fn_roundtrip`: register `echo`, which returns its input. JS `await __host.echo(JSON.stringify({a:1}))` comes back intact.
  - `host_fn_error_rejects`: a host function returns `Err("nope")`. JS sees a rejection whose message contains `"nope"`.
- [ ] **Step 2: Run them and confirm they fail.** Run `cargo test -p pidroid-core --test runtime_basic`. Expected: FAIL (doesn't compile).
- [ ] **Step 3: Implement `QuickJsRuntime`.**
  - Use `rquickjs::AsyncRuntime` and `AsyncContext`, with the module loaded via `Module::declare`.
  - Host functions become `Async` closures that return promises, resolved when the Rust future completes.
- [ ] **Step 4: Run them and confirm they pass.** Expected: PASS.
- [ ] **Step 5: Commit.** Run `git commit -am "feat: AgentRuntime trait and QuickJS runtime with async host functions"`.

### Task 3: Heap cap and CPU watchdog

**Files:**
- Modify: `core/crates/pidroid-core/src/runtime/quickjs.rs`
- Test: `core/crates/pidroid-core/tests/runtime_limits.rs`

**Interfaces:**
- Consumes: `RuntimeLimits` and `RuntimeError` (Task 2).
- Produces: `call` returns `Err(RuntimeError::HeapExhausted)` or `Err(RuntimeError::CpuBudgetExceeded)`. After either error, the runtime must be dropped. Callers recreate it (spec §7.2, Watchdog).

- [ ] **Step 1: Write the failing tests:**
  - `infinite_loop_is_interrupted`: limits `cpu_budget = 200ms`. Calling `while(true){}` returns `CpuBudgetExceeded` within 1 s.
  - `heap_growth_is_capped`: limits `heap_bytes = 16 MiB`. A loop pushing 1 MiB strings returns `HeapExhausted`, and the test process stays alive.
  - `async_wait_does_not_consume_budget`: a 500 ms host-function `sleep` with a 200 ms budget succeeds. Only time spent executing JS counts.
- [ ] **Step 2: Run them and confirm they fail.** Expected: FAIL.
- [ ] **Step 3: Implement the limits.**
  - Heap: `Runtime::set_memory_limit`.
  - CPU: `set_interrupt_handler`, which checks an `Instant` reset whenever control enters JS. Map QuickJS's "out of memory" and "interrupted" exceptions to the two variants.
- [ ] **Step 4: Run them and confirm they pass.** Expected: PASS.
- [ ] **Step 5: Commit.** Run `git commit -am "feat: runtime heap cap and CPU watchdog"`.

### Task 4: Web API shims (non-network)

**Files:**
- Create: `core/crates/pidroid-core/src/shims/{mod.rs,timers.rs,encoding.rs,url.rs,abort.rs,crypto.rs,clone.rs}`
- Test: `core/crates/pidroid-core/tests/shims.rs`

**Interfaces:**
- Produces: `pub fn install_shims(ctx: &rquickjs::Ctx) -> rquickjs::Result<()>`, called by `QuickJsRuntime::new`.

- [ ] **Step 1: Write the failing tests.** Each one is a JS snippet run through `call`:
  - `timers`: `await new Promise(r => setTimeout(r, 20))` resolves. `clearTimeout` prevents the callback from running. `setInterval` fires at least twice in 70 ms at a 20 ms interval.
  - `encoding`: `new TextDecoder().decode(new TextEncoder().encode("héllo 🙂"))` equals the input. A decoder with `{stream:true}` reassembles a 4-byte emoji split across two chunks.
  - `url`: `new URL("../b?x=1#h", "https://a.example/p/q").href` is `"https://a.example/b?x=1#h"`. `URLSearchParams` round-trips.
  - `abort`: an `AbortController` signal fires `abort` listeners, and `signal.aborted` is `true`.
  - `crypto`:
    - `crypto.randomUUID()` matches `/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/`;
    - `getRandomValues(new Uint8Array(16))` is not all zero;
    - `subtle.digest("SHA-256", enc("abc"))` hex equals `ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad`.
  - `clone`: `structuredClone({a:[1,{b:2}], d: new Date(0)})` deep-equals the input and is not the same object. `queueMicrotask` runs before a resolved `setTimeout(0)`.
- [ ] **Step 2: Run them and confirm they fail.** Expected: FAIL.
- [ ] **Step 3: Implement the shims.** Use `llrt_modules` where it compiles cleanly for `aarch64-linux-android`; otherwise write them in Rust. Exclude all `llrt_modules` networking (spec §7.2).
- [ ] **Step 4: Run them and confirm they pass.** Expected: PASS.
- [ ] **Step 5: Commit.** Run `git commit -am "feat: Web API shims for the agent runtime"`.

### Task 5: Broker-backed `fetch` with generic secret binding

**Files:**
- Create: `core/crates/pidroid-core/src/egress/{mod.rs,secrets.rs}`, `core/crates/pidroid-core/src/shims/fetch.rs`
- Test: `core/crates/pidroid-core/tests/egress.rs`

**Interfaces:**
- Produces:
  ```rust
  pub struct SecretBinding { pub name: String, pub origins: Vec<String>, pub header: String, pub prefix: String }
  pub struct Egress; impl Egress {
      pub fn new(allowed_origins: Vec<String>, bindings: Vec<(SecretBinding, String /*value*/)>) -> Self;
  }
  pub enum EgressError { OriginNotAllowed(String), PlaceholderMisuse(String), Network(String) }
  ```
- Produces the JS side: `fetch`, `Headers`, `Request`, `Response` (`.text()`, `.json()`, `.arrayBuffer()`, `.body` as a `ReadableStream<Uint8Array>`) and `ReadableStream`. These are backed by host functions `fetch_open`, `fetch_read` and `fetch_abort`, using pull-based streaming.
- Phase 0 grant model: a static origin allowlist. The full broker arrives in Phase 1.

- [ ] **Step 1: Write the failing tests.** Use a `wiremock` server; the mock server's origin is added to the allowlist and bindings.
  - `fetch_json_ok`: GET returns `{"ok":true}`, and JS `res.json()` matches.
  - `stream_chunks_intact`: the server sends 3 chunks, with a 4-byte UTF-8 emoji split across chunk boundaries plus 1 KiB of binary `0..=255`. JS reassembles the bytes exactly. *(Review Focus 5.)*
  - `placeholder_in_header_substituted`: the request has header `x-api-key: pidroid-secret:anthropic`, and the mock asserts it received the real value `test-key`.
  - `placeholder_in_body_refused`: the body contains `pidroid-secret:anthropic`. The result is `PlaceholderMisuse`, and the mock received 0 requests. *(Review Focus 2.)*
  - `placeholder_in_url_refused`: same as above, but in the query string.
  - `placeholder_to_unbound_origin_refused`: the correct header, sent to a second, allowed origin that is not in the binding, is refused.
  - `origin_not_allowed`: fetching an unlisted origin rejects with an error containing `OriginNotAllowed`.
  - `abort_cancels`: an aborted signal rejects with `AbortError`.
- [ ] **Step 2: Run them and confirm they fail.** Expected: FAIL.
- [ ] **Step 3: Implement it.**
  - Use `reqwest` with rustls and a manual redirect policy that re-checks the allowlist on every hop.
  - Scan the method, URL, every header and the whole body for `pidroid-secret:` before sending.
  - Substitute the placeholder only when the header name equals `binding.header` and the origin is in `binding.origins`. Otherwise return `PlaceholderMisuse`.
- [ ] **Step 4: Run them and confirm they pass.** Expected: PASS.
- [ ] **Step 5: Commit.** Run `git commit -am "feat: broker-backed fetch with generic header secret binding"`.

### Task 6: Locked-down SQLite facade and Durable storage conformance

**Files:**
- Create: `core/crates/pidroid-core/src/storage/facade.rs`, `runtime-js/src/storage.ts`, `runtime-js/src/test-runner.ts`
- Test: `core/crates/pidroid-core/tests/storage_facade.rs`, `core/crates/pidroid-core/tests/storage_conformance.rs`

**Interfaces:**
- Produces in Rust: `pub struct SqliteFacade; impl SqliteFacade { pub fn open(path: &Path) -> Result<Self, String>; pub fn host_fns(self: Arc<Self>) -> HashMap<String, HostFn>; }`. The host functions are `sql_exec`, `sql_run`, `sql_get`, `sql_all`, `sql_begin`, `sql_commit`, `sql_rollback` and `sql_close`. Arguments are JSON `{sql, params, tx?}`.
- Produces in TS: `export function hostSqliteDatabase(): SqliteDatabase`, implementing Durable's facade interface (`exec/run/get/all/transaction/close`).
  - `transaction(cb)` queues every other call until `cb` settles, per the Durable README's "Storage" section.
- Produces in TS: `export async function runSuite(register: (api: {describe, it, expect}) => void): Promise<{passed: number, failed: {name: string, error: string}[]}>`.

- [ ] **Step 1: Write the failing tests (Rust).**
  - `attach_denied`: `sql_exec("ATTACH DATABASE 'other.db' AS o")` returns an error containing `not authorized`, and `other.db` does not exist afterwards. *(Review Focus 1.)*
  - `vacuum_into_denied`: `VACUUM INTO '/tmp/x.db'` is denied, and the file is not created.
  - `pragma_allowlist`: `PRAGMA journal_mode=DELETE` is denied. `PRAGMA user_version` and `PRAGMA table_info(t)` are allowed.
  - `load_extension_denied`: `SELECT load_extension('x')` is denied.
  - `wal_normal`: after `open`, `PRAGMA journal_mode` is `wal` and `PRAGMA synchronous` is `1`.
- [ ] **Step 2: Write the failing conformance test.** `storage_conformance.rs` boots the bundle with the facade's host functions. It calls a bundle export, `runStorageConformance()`, which runs Durable's `registerStorageConformance` via `runSuite`, and asserts that `failed` is empty.
- [ ] **Step 3: Run them and confirm they fail.** Expected: FAIL.
- [ ] **Step 4: Implement the facade.**
  - Use `rusqlite` with the `bundled` feature and `Connection::authorizer`. Build the pragma allowlist from the pragmas the conformance run actually issues: log denials, then add only what Durable needs.
  - Write `runSuite` as a small describe/it runner over `@vitest/expect`.
  - Export `runStorageConformance` from the bundle's test entry (`runtime-js/src/conformance.ts`), included only when building with `--conformance`.
- [ ] **Step 5: Run them and confirm they pass.** Expected: PASS, with no conformance failures.
- [ ] **Step 6: Commit.** Run `git commit -am "feat: locked-down SQLite facade passing Durable storage conformance"`.

### Task 7: VFS-backed `ExecutionEnv` and env conformance

**Files:**
- Create: `core/crates/pidroid-core/src/vfs/mod.rs`, `runtime-js/src/env.ts`
- Test: `core/crates/pidroid-core/tests/vfs.rs`, `core/crates/pidroid-core/tests/env_conformance.rs`

**Interfaces:**
- Produces in Rust: `pub struct Vfs; impl Vfs { pub fn new(root: PathBuf) -> Self; pub fn host_fns(self: Arc<Self>) -> HashMap<String, HostFn>; }`. The host functions are `fs_read`, `fs_write`, `fs_stat`, `fs_list` and `fs_delete`, and they take virtual paths (`/workspace/...`).
- Produces in TS: `export function hostExecutionEnv(): ExecutionEnv`. `exec` throws `"exec unsupported"` (spec §7.4).

- [ ] **Step 1: Write the failing tests:**
  - `dotdot_rejected`: `fs_read("/workspace/../etc/passwd")` is rejected.
  - `symlink_escape_rejected`: a symlink inside the root pointing outside it is rejected on read.
  - `roundtrip`: write then read returns the same bytes.
- [ ] **Step 2: Write the failing conformance test.** `env_conformance.rs` runs Durable's `registerEnvConformance` against `hostExecutionEnv()`. Tests that require `exec` are expected to fail, and the test records exactly that set.
- [ ] **Step 3: Run them and confirm they fail.** Expected: FAIL.
- [ ] **Step 4: Implement the VFS.** Port the canonicalization logic from the current app's `src-tauri/src/fs_bridge.rs` on `main`: reject `..`, canonicalize, then check with `starts_with`, then re-check the symlink leaf.
- [ ] **Step 5: Run them and confirm they pass.** Expected: PASS. The only conformance failures are the `exec`-dependent cases.
- [ ] **Step 6: Commit.** Run `git commit -am "feat: VFS-backed ExecutionEnv passing Durable env conformance"`.

### Task 8: Headless cloud turn through Pi Durable

**Files:**
- Create: `core/crates/pidroid-core/src/agent.rs`, `runtime-js/src/harness-adapter.ts` (replacing the stub), `core/crates/pidroid-cli/src/main.rs`
- Create: `core/crates/pidroid-core/tests/fixtures/anthropic_stream.sse` (a recorded SSE response with one text answer)
- Test: `core/crates/pidroid-core/tests/turn.rs`

**Interfaces:**
- Consumes: Tasks 2–7.
- Produces in TS:
  ```ts
  type BootConfig = { model: { provider: "anthropic"; id: string; baseUrl: string }; apiKeyPlaceholder: "pidroid-secret:anthropic" };
  export async function boot(cfg: BootConfig): Promise<void>;            // Harness.open over hostSqliteDatabase(), root conversation
  export async function submit(text: string, requestId: string): Promise<{ entries: { role: string; text: string }[] }>;
  export async function resume(): Promise<void>;                          // harness.resume() + wait for idle
  export async function transcript(): Promise<{ role: string; text: string }[]>;
  ```
- Produces in Rust: `pub struct Agent; impl Agent { pub async fn start(data_dir: &Path, anthropic_base_url: &str, api_key: String) -> Result<Self, RuntimeError>; pub async fn submit(&mut self, text: &str, request_id: &str) -> Result<Vec<(String,String)>, RuntimeError>; pub async fn resume(&mut self) -> Result<(), RuntimeError>; pub async fn transcript(&mut self) -> Result<Vec<(String,String)>, RuntimeError>; }`
- Produces the CLI: `pidroid-cli --data <dir> --base-url <url> turn "<text>"`. The API key comes from the environment variable `ANTHROPIC_API_KEY`. The CLI prints the transcript as JSON lines.

- [ ] **Step 1: Write the failing tests:**
  - `cloud_turn_completes`: a wiremock server serves `fixtures/anthropic_stream.sse` at `/v1/messages` and asserts that header `x-api-key` equals `test-key`. `Agent::submit("hello","r1")` returns entries ending with an assistant entry whose text equals the fixture's text.
  - `submission_idempotent`: submitting `"hello"` with `requestId "r1"` twice produces exactly one user entry.
  - `missing_api_key_errors`: `Agent::start` with an empty key fails with an error containing `ANTHROPIC_API_KEY`.
- [ ] **Step 2: Run them and confirm they fail.** Expected: FAIL.
- [ ] **Step 3: Implement it.**
  - `harness-adapter.ts` uses `Harness.open(storage, { models, registry }, context)`, with models from pi-ai `createModels()` and the Anthropic provider configured with `apiKey: cfg.apiKeyPlaceholder` and `baseUrl`.
  - `Agent::start` wires up:
    - the `SqliteFacade` at `<data>/harness.db`;
    - the `Vfs` at `<data>/vfs`;
    - `Egress` with the allowlist `[base_url origin]` and the binding `{name:"anthropic", origins:[base_url origin], header:"x-api-key", prefix:""}`.
- [ ] **Step 4: Run them and confirm they pass.** Expected: PASS.
- [ ] **Step 5: Commit.** Run `git commit -am "feat: headless cloud turn through Pi Durable in the Rust-owned runtime"`.

### Task 9: Kill mid-stream and resume

**Files:**
- Test: `core/crates/pidroid-core/tests/kill_resume.rs`
- Modify: `core/crates/pidroid-cli/src/main.rs` (add a `resume` subcommand)

**Interfaces:**
- Consumes: the `Agent` and the CLI (Task 8).
- Produces the CLI: `pidroid-cli --data <dir> --base-url <url> resume`. It resumes, waits for the agent to go idle, and prints the transcript.

- [ ] **Step 1: Write the failing test.** `killed_mid_stream_resumes_once` *(Review Focus 3)*:
  1. Wiremock serves the SSE with a 2 s delay after the first event on the first request, and serves it in full on later requests.
  2. The test spawns `pidroid-cli turn "hello"`, waits until the mock has received 1 request, then `SIGKILL`s the process.
  3. It runs `pidroid-cli resume`.
  4. It asserts that the transcript has exactly one user entry and exactly one assistant entry, whose text equals the fixture's text.
- [ ] **Step 2: Run it and confirm it fails.** Expected: FAIL.
- [ ] **Step 3: Implement the `resume` subcommand** calling `Agent::resume`.
- [ ] **Step 4: Run it and confirm it passes.** Expected: PASS.
- [ ] **Step 5: Answer the open question (spec §14).** Add `runtime_restart_counts`: start an agent, drop the runtime mid-turn by triggering `CpuBudgetExceeded` through a test hook, reopen, and record whether Durable's restart count for the task went up. Assert nothing yet; print the result for the spike report.
- [ ] **Step 6: Commit.** Run `git commit -am "test: kill mid-stream and resume completes once"`.

### Task 10: `Intl` audit of the bundled code

**Files:**
- Create: `runtime-js/scripts/intl-audit.mjs`
- Test: `core/crates/pidroid-core/tests/intl.rs`

**Interfaces:**
- Produces: `npm run intl-audit`, which prints every `Intl.` member referenced in `dist/agent.mjs`, with counts.

- [ ] **Step 1: Write the failing test.** `intl_paths_work`: for each `Intl` member that the audit lists, run a smoke call in the runtime (e.g. `new Intl.NumberFormat("en-US").format(1234.5)`). Assert that it either returns a string, or that a polyfill has been registered for it.
- [ ] **Step 2: Run the audit and the test.** Expected: FAIL for any member with neither support nor a polyfill.
- [ ] **Step 3: Add polyfills.** Install minimal polyfills in `runtime-js/src/node-shims/intl.ts` for the members that are actually used. If a member can't reasonably be polyfilled, record it for the spike report: this is the V8 trigger (spec §11).
- [ ] **Step 4: Run it and confirm it passes.** Expected: PASS, or a documented V8 trigger.
- [ ] **Step 5: Commit.** Run `git commit -am "feat: Intl audit and polyfills for the bundled runtime"`.

### Task 11: Android build and device measurements

**Files:**
- Create: `android/spike-app/` (one Activity; Gradle; `jniLibs` from `cargo ndk`)
- Create: `core/crates/pidroid-core/src/jni.rs` (behind `#[cfg(target_os = "android")]`)

**Interfaces:**
- Consumes: the `Agent` (Task 8).
- Produces the JNI entry point `Java_app_pidroid_spike_Native_runSpike(env, _, dataDir: JString, baseUrl: JString, apiKey: JString) -> jstring`. It returns JSON: `{ "bootMs": number, "turnOverheadMs": number[], "turnOk": boolean }`.
  - `bootMs` is the time from the call until `Agent::start` returns.
  - `turnOverheadMs` is the wall time of each of 10 turns against a local mock server, minus the mock's own response time.

- [ ] **Step 1: Cross-compile.** Run `cargo ndk -t arm64-v8a -o android/spike-app/app/src/main/jniLibs build --release -p pidroid-core`. Expected: `libpidroid_core.so` is produced.
- [ ] **Step 2: Add the mock server.** The app runs an in-process HTTP server (`NanoHTTPD`) that serves the Task 8 SSE fixture on `127.0.0.1`, so overhead is measured without network variance.
- [ ] **Step 3: Run on the project owner's Pixel 10 Pro.** Expected: `turnOk` is `true`.
- [ ] **Step 4: Run the functional gate on an emulator.** Use the latest system image; this confirms that `turnOk` holds off the owner's device too.
- [ ] **Step 5: Commit.** Run `git commit -am "feat: Android spike app with boot and turn-overhead measurement"`.

### Task 12: Spike report and decision

**Files:**
- Create: `docs/superpowers/spikes/2026-11-24-spike-0.1-js-host.md`

- [ ] **Step 1: Write the report.** Use a table with one row per gate from spec §11, Phase 0:
  - conformance (Tasks 6–7);
  - kill and resume (Task 9);
  - `Intl` (Task 10).

  Then add the performance guidelines (Task 11): boot ms against 300, and the median and p95 turn overhead against 50.

  Then record:
  - the `restartLimit` finding (Task 9, Step 5);
  - the decision: **QuickJS confirmed**, or **V8 fallback triggered**, with the triggering gate named.
- [ ] **Step 2: Record the open question.** Add the `restartLimit` result to the design doc's §14 open-questions table.
- [ ] **Step 3: Commit.** Run `git commit -am "docs: spike 0.1 report and engine decision"`.

---

## Later plans

These are written after this spike's report:

- **Phase 1 (foundation):**
  - the broker and approvals;
  - surfaces and the Flutter shell;
  - the foreground service and waker;
  - the v1 built-ins.
- **Phase 2 (extensions and code execution).**
- **Phase 3 (on-device models).**
- **Phase 4 (release readiness).**
