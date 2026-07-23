# JavaScript Execution Tool — Design Spec

**Status:** Approved design. Ready for implementation planning.

**Date:** 2026-07-14

**Amended (2026-07-23):** The "no OPFS" / "filesystem sandbox only" statements below describe the **guest's ambient** access, which is unchanged — the guest still sees only ECMAScript built-ins plus the injected `fs`/`console`/`fetch`. What changed: the injected `fs` is now backed by the layer-2 `LayerDispatcher` (not a raw `invoke`), so it reaches OPFS mounts **per the per-mount layer-2 policy**, exactly like the agent's own file tools. See [`../decisions/2026-07-23-js-tool-layer2-fs-access.md`](../decisions/2026-07-23-js-tool-layer2-fs-access.md).

**Decision record:** [`../decisions/2026-07-14-js-tool-quickjs-wasm.md`](../decisions/2026-07-14-js-tool-quickjs-wasm.md) — records why QuickJS-in-WASM in a dedicated worker was chosen over a blob-URL worker, native `rquickjs`, Jetpack JavaScriptEngine, in-agent-worker hosting, and a checkout pool. Read it before proposing a different substrate.

**Phasing.** Phase 1 (plan: [`../plans/2026-07-14-javascript-tool-phase-1.md`](../plans/2026-07-14-javascript-tool-phase-1.md)) delivers the tool end-to-end alongside bash. Later phases (named here so deferred work has a home): **Phase 2 — evaluation & bash retirement decision** (compare the two tools on real tasks; if the JS tool wins, plan the deletion of the WASI subsystem as its own phase). **Phase 3 — capability growth** (network host API routed through Rust, isomorphic-git, persistent REPL state per session) — **network access is fully delivered**, across two sub-phases: **2B** (plan: [`../plans/2026-07-15-javascript-fetch-phase-2b.md`](../plans/2026-07-15-javascript-fetch-phase-2b.md)) shipped a WHATWG-aligned, non-streaming `fetch`/`Headers`/`Request`/`Response` guest surface, every request routed through the Rust `net_fetch` command and gated per-origin by the existing `ApprovalStore`; **2C** (plan: [`../plans/2026-07-15-javascript-fetch-phase-2c-streaming.md`](../plans/2026-07-15-javascript-fetch-phase-2c-streaming.md)) then added a real streaming `response.body` `ReadableStream` (pull-based, over `net_fetch_open`/`net_fetch_read`/`net_fetch_abort` — see [`../decisions/2026-07-20-js-fetch-pull-streaming.md`](../decisions/2026-07-20-js-fetch-pull-streaming.md)), `AbortSignal` network cancellation, `Blob`/`File`/`FormData` bodies, and full `redirect` mode handling (`mode`/`credentials` remain documented no-ops on the native transport). See `docs/architecture/security.md` § "Network access" for the delivered enforcement model. isomorphic-git and persistent REPL state remain undelivered. **Phase 4 — alternative engines if profiling demands** (Jetpack `JsEngine` implementation on Android behind the same interface).

---

## Goals

- The LLM can execute arbitrary JavaScript programs against the project sandbox: batch file transformations, computation, structured-data manipulation — work that today needs a shell or many round-trips through read/write tools.
- The executed code is **capability-scoped**: it can touch exactly what the injected host API exposes (filesystem in v1) and nothing else — no ambient globals, no network, no OPFS, no DOM.
- Rust stays the sole security boundary: every host fs call routes through the same `fs_bridge` commands and `enforce_approval` gates as the read/write/edit tools.
- Runaway code is bounded three ways: VM-level deadline interrupt, engine memory limit, and a guaranteed `worker.terminate()` hard kill.
- The engine and its hosting are swappable behind a uniform `JsEngine` interface — the `ToolDefinition`, prompt text, and security layer never know which engine runs the code.
- The design is subagent-ready: N agents executing JS concurrently is a capacity question (a semaphore), not an architecture change.

## Non-goals (v1)

- Removing or degrading the `bash` tool. This phase adds; retirement is a later, evidence-based decision.
- Network access from guest code (Phase 3, via a host API routed through Rust — never direct `fetch`).
- Persistent REPL state across tool calls (the worker-per-agent ownership model enables it later; v1 runs each call in a fresh context).
- Node.js API emulation inside the guest. The guest gets ECMAScript + our host API, not `require("fs")`.
- iOS/desktop-specific engine work. `quickjs-emscripten` runs everywhere the WebView does; that's the point.

---

## Background: why this tool

See the decision record for the full evidence. The short version: pi-coding-agent treats bash as one pluggable `ToolDefinition` among peers, not a structural requirement; PiDroid's Unix emulation is a ~4,700-LOC bash-only island with a steep per-tool WASI porting roadmap (git needs custom host sockets, ripgrep/sed/awk have no WASI builds); and the JS-world equivalents of the roadmap (isomorphic-git, JS regex search) are cheap. LLMs are demonstrably strong at "write a program against a documented API" (analysis-tool / code-interpreter precedent).

---

## Section 1 — Tool surface (what the LLM sees)

One tool, registered through the same `customTools` array as the other seven (`src/agent/worker.ts`), wrapped by `gateToolDef` like everything else.

```ts
// src/agent/js-tool.ts
createJavascriptToolDefinition(cwd, { engineManager }): ToolDefinition
```

- **name:** `javascript`
- **parameters:** `{ code: string, timeout?: number }` (TypeBox schema). `timeout` in ms, default 60 000, hard cap 300 000.
- **description** (for the LLM, abridged intent): "Execute a JavaScript program in a sandboxed environment with filesystem access via the `fs` API. Use for computation, text/JSON transformation, and batch file operations. Top-level `await` is supported. The value of the final expression and all `console.log` output are returned."
- **promptSnippet:** one line for the system prompt's Available-tools section.
- **promptGuidelines:** steer division of labor while bash coexists, e.g. "Prefer the javascript tool over bash for computation, structured-data work, and multi-file batch edits; prefer grep/find/ls for exploration." (When bash is later removed, pi's `hasBash` guidelines disappear automatically and these stand alone.)
- **executionMode:** `"sequential"`.
- **execute:** delegates to `JsEngineManager.run(agentKey, code, {timeout, signal})`; streams nothing in v1 (result returned whole; `onUpdate` streaming of console output is a possible Phase 3 nicety).

### Guest environment contract

The program runs in a fresh QuickJS context, wrapped in an async IIFE (top-level `await` works). Available:

- **ECMAScript built-ins** as provided by QuickJS (JSON, Math, RegExp, Promise, etc.). No `setTimeout`, no `fetch`, no `TextEncoder`, no dynamic `import` — absence is the sandbox, and the tool description says so.
- **`console.log` / `console.warn` / `console.error`** — captured, concatenated in order, returned in the tool result.
- **`fs` host API** (all async, all paths POSIX-absolute or cwd-relative, resolved against `VIRTUAL_CWD`):

```ts
fs.readFile(path): Promise<string>
fs.writeFile(path, content: string): Promise<void>
fs.readDir(path): Promise<Array<{ name: string; isDir: boolean }>>
fs.stat(path): Promise<{ isDir: boolean }>
fs.exists(path): Promise<boolean>
fs.mkdir(path): Promise<void>          // recursive
fs.glob(pattern, cwd?): Promise<string[]>
```

Text-only file contents in v1, mirroring the existing `fs_read_file`/`fs_write_file` contract — binary support is a shared limitation with the fs tools, not a new one.

### Result contract

```
{ output: string, error?: string }
```

`output` = captured console output, then (if the program completes with a non-undefined value) the completion value rendered via `JSON.stringify(value, null, 2)` (falling back to `String(value)` for non-serializable values). Truncated to 64 KB with an explicit truncation marker. `error` = message + guest stack for throws; distinct, actionable messages for timeout ("execution exceeded Nms and was terminated"), memory limit, and abort. Errors return as failed tool results (`isError`), never as exceptions out of `execute`.

---

## Section 2 — Architecture

```
main thread                    agent worker                      JS engine worker
───────────                    ────────────                      ────────────────
worker-tauri-host  ◄─spawn──   JsEngineManager                   entry.ts
  (existing relay,             │  per-agent worker map           │ QuickJsEngine
   new worker kind)            │  global semaphore (cap 2)       │  (quickjs-emscripten,
                               │  deadline → terminate+respawn   │   asyncify variant)
Tauri fs_bridge (Rust) ◄─invoke─ host-call handler ◄──port msgs──┤ fs.* host stubs
  enforce_approval               (fulfills fs.* via invoke)      │ console capture
```

### 2.1 The `JsEngine` interface (the swap seam)

```ts
// src/agent/js-engine/types.ts
export interface JsEngine {
  exec(code: string, opts: {
    host: JsHostApi;
    timeout: number;          // ms; VM deadline, not just a wall-clock kill
    signal: AbortSignal;
  }): Promise<JsExecResult>;
}

export interface JsExecResult { output: string; error?: string }

export interface JsHostApi {
  readFile(path: string): Promise<string>;
  writeFile(path: string, content: string): Promise<void>;
  readDir(path: string): Promise<Array<{ name: string; isDir: boolean }>>;
  stat(path: string): Promise<{ isDir: boolean }>;
  exists(path: string): Promise<boolean>;
  mkdir(path: string): Promise<void>;
  glob(pattern: string, cwd?: string): Promise<string[]>;
}
```

Everything above this interface (tool, prompt, gating, manager) is engine-agnostic. `QuickJsEngine` is the v1 implementation; a Jetpack-backed implementation is the sanctioned future alternative (decision record §Jetpack).

### 2.2 `QuickJsEngine`

> **Corrected in Phase 1 Task 7** (see the decision record's "Correction" section): `quickjs-emscripten`'s asyncify release variant, as originally specified below, is broken for more than one sequential host call per program — verified in both Node and a real browser. The implementation uses the **release SYNC** variant instead, with host calls exposed via the deferred-promise pattern (`ctx.newFunction` + `ctx.newPromise(nativePromise)` + `executePendingJobs`) rather than `newAsyncifiedFunction`. The bullet list below is preserved for historical context; where it says "asyncified function" / "suspends the guest", read "deferred promise resolved via a pumped job queue" — the guest-visible behavior (`await fs.readFile(...)` etc.) is identical either way.

`quickjs-emscripten`, asyncify **release** variant (exact variant package pinned in Phase 1 Task 1 after the tri-environment spike). Per `exec()`:

- Fresh runtime + context. **Memory limit 64 MB** (`runtime.setMemoryLimit`), **stack limit** at the library default.
- **Interrupt handler**: fires periodically during evaluation; returns "interrupt" once `now > deadline` **or** an abort flag is set. This kills pure-compute infinite loops without any worker involvement. (**Corrected post-Task-7**: the sentence below had this backwards. The interrupt handler only runs while the guest is actively executing QuickJS bytecode, so it's exactly the compute-bound case — e.g. an infinite loop — that the abort flag lands on promptly. While the guest is suspended awaiting a host call, control has left the interpreter loop entirely and the interrupt handler can't fire at all; that case relies on the worker-level terminate fallback instead — see §2.4's Abort bullet, also corrected.)
- Host functions registered as asyncified functions; each `fs.*` call suspends the guest, performs the async host call, resumes with the result or re-throws the host error into the guest (so guest `try/catch` sees `NeedsApproval:`-style messages from Rust).
- Console capture via injected `console` object; output buffer enforces the 64 KB cap incrementally (a `console.log` loop can't OOM the worker).
- Context/runtime disposed after every call (v1; persistent-context mode is a Phase 3 flag on the manager, not an engine change).

~~Asyncify constraint (load-bearing): **one suspended execution per WASM instance.** The engine therefore serializes; concurrency exists only across workers. This is a hard reason the manager is worker-per-agent — see decision record.~~ No longer applies post-correction (the sync variant has no such constraint) — the manager still serializes per worker and is still worker-per-agent, but now by choice (isolation, kill-ability) rather than hard requirement. See decision record.

### 2.3 The engine worker

`src/js-engine-worker/entry.ts` — a new, small worker (statically imports the engine; no module transfer, no preopens, no WASI, no JSPI):

- Receives `{ kind: "js_run", id, code, timeout }` over its MessagePort; replies `{ kind: "js_result", id, output, error? }`.
- Fulfills `JsHostApi` by **relaying host calls to the agent worker**: `{ kind: "js_host_call", id, method, args }` → `{ kind: "js_host_result", id, value | error }`. The agent worker handles these with a `JsHostApi` implementation backed by its existing proxied Tauri `invoke` (same `fs_read_file`/`fs_write_file`/`fs_stat`/`fs_readdir`/`fs_exists`/`fs_mkdir` commands as `ExecutionEnvAdapter`, plus the `findOps`-style JS glob walk). Keeping fulfillment in the agent worker keeps one Tauri proxy and leaves room for host APIs that need agent-side state.
- Spawned from the **main thread** (nested-worker ban) via a new `spawn_js_engine_worker` message kind in `src/lib/worker-tauri-host.ts` — same shape as `spawn_tool_worker` but with **no child/grandchild spawn relays** (JS programs don't fork) and **no compiled-module transfer**.

Wire protocol lives in `src/agent/js-engine/types.ts` next to the interfaces; it is four message shapes, total.

### 2.4 `JsEngineManager` (worker-per-agent, capped)

`src/agent/js-engine/manager.ts`, owned by the agent worker:

- **Map: agentKey → engine worker.** v1 has exactly one agent session, so one entry; the map + semaphore are written for N because subagents will multiply agentKeys, not change the design.
- **Lazy spawn** on an agent's first `run()`; **idle teardown** after 5 min unused.
- **Global semaphore, cap 2** (const, revisit with subagents): callers past the cap queue FIFO. Bounds total engine memory on mobile.
- **Per-run watchdog**: `timeout + grace (5 s)` wall clock. The in-engine deadline interrupt should fire first; if the worker doesn't reply by the watchdog (engine bug, wedged asyncify state), `worker.terminate()` + reject with the timeout error + drop the map entry (next call respawns). This is the guaranteed kill.
- **Abort**: `signal` → send an abort message (lands promptly for a compute-bound guest, via the interrupt handler) **and** unconditionally arm a short terminate fallback (2 s) — this is what actually settles the run when the guest is suspended awaiting a host call, since the abort message has nothing to interrupt there. (**Corrected post-Task-7**: this bullet previously had the two cases swapped; see §2.2's Interrupt handler bullet.)
- **Serialization per worker**: one in-flight run per engine worker (asyncify constraint); within a session pi's `executionMode: "sequential"` already enforces this, the manager enforces it defensively anyway.
- Kill isolation: terminating agent A's worker never touches agent B's.

This subsumes the old "Option 2 single-worker manager" — it is the same terminate-and-respawn logic generalized from 1 to N. Explicitly **not** a checkout pool: no pre-warm, no anonymous reuse across agents (state-leak hazard + kills would have cross-agent collateral).

---

## Section 3 — Security model

Layered, consistent with [`security.md`](../../architecture/security.md):

1. **Capability sandbox (new, in front):** the guest sees only ECMAScript built-ins + the injected `fs`/`console`. QuickJS-in-WASM means even an engine memory-safety exploit is confined to the instance's linear memory and the injected imports — it cannot reach OPFS, IndexedDB, `fetch`, or Tauri IPC, because none are imported.
2. **Rust enforcement (existing, unchanged, authoritative):** every host fs call is a `fs_bridge` command — path validation, sandbox-root prepending, symlink-escape rejection, `enforce_approval` on dangerous paths. `NeedsApproval:` errors propagate into the guest as thrown host errors and, uncaught, into the tool result.
3. **Permission gating (existing):** the tool is wrapped by `gateToolDef`; the `permission-gate` extension's `GATED_TOOLS` gains `javascript` so users are prompted exactly as for bash/write/edit.
4. **Resource limits:** 64 MB engine memory limit, 64 KB output cap, 60 s default / 300 s max deadline, watchdog terminate, semaphore cap 2.

Threat model note: the code is LLM-authored and therefore **semi-trusted at best** — prompt injection via file contents the agent read is the canonical path to hostile guest code. That is why the substrate decision privileged containment over speed.

---

## Section 4 — What this changes elsewhere

- **System prompt:** no changes needed. While bash coexists, pi emits its `hasBash` guidelines as today; the JS tool contributes its own snippet/guidelines. When bash is retired (Phase 2 decision), its guidelines vanish automatically.
- **UI:** default tool-call shell renders the `javascript` tool acceptably in v1 (code param + text result). A syntax-highlighted `renderCall` is a polish item, not Phase 1.
- **Pi RPC:** no new commands. (Bash's `bash`/`abort_bash`/`bash_capabilities` surface is untouched; the JS tool has no equivalent of `bash_capabilities` because it has no degraded mode — no JSPI dependency.)
- **Platform floor:** the tool works wherever `WebAssembly.compile` works (CSP already carries `wasm-unsafe-eval`). Notably it does **not** require JSPI, so on pre-137 WebViews where bash is degraded, the JS tool still runs.
- **Bug-shape checklist** (per [`test-infrastructure.md`](../../dev/test-infrastructure.md) § Common bug shapes): the engine-worker protocol is a new wire surface (wire-shape tests required); the manager's respawn path is a worker-restart surface (restart-gap test required).

## Open questions (tracked into Phase 1 tasks, not blockers)

1. Exact `quickjs-emscripten` variant + how its `.wasm` is served through Vite/Tauri asset protocol on Android (Task 1 spike; expected: bundled asset, `compileStreaming`, same as existing WASM assets but via the package's loader hooks).
2. Whether guest errors should include a source-mapped line number for the LLM (nice for self-correction; depends on what QuickJS reports for wrapped code).
3. `agentKey` derivation once subagents exist (session id vs. runtime instance) — deferred with subagents themselves.
