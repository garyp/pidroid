# Decision: JavaScript execution tool via QuickJS-in-WASM (worker-hosted)

**Status:** Accepted (2026-07-14)
**Spec:** [`../specs/2026-07-14-javascript-tool-design.md`](../specs/2026-07-14-javascript-tool-design.md)
**Plan:** [`../plans/2026-07-14-javascript-tool-phase-1.md`](../plans/2026-07-14-javascript-tool-phase-1.md)

## Context

PiDroid's `bash` tool is backed by a WASI micro-shell (`wash` + uutils `coreutils`) bridged to Tauri via JSPI. An architecture review (2026-07-14) asked whether emulating a Unix system is actually necessary, or whether an **arbitrary-JavaScript execution tool** plus the existing filesystem tools could serve the agent as well or better.

### Findings that motivated the decision

**Pi is barely coupled to bash.** In `@earendil-works/pi-coding-agent` 0.75.4:

- Tools are injected, not assumed. PiDroid already passes all seven tools as `customTools` with `noTools: "builtin"` (`src/agent/worker.ts`); `pi-agent-core`'s loop is tool-agnostic. Nothing throws if no tool named "bash" exists.
- Bash execution reduces to one seam: `BashOperations.exec(command, cwd, {onData, signal, timeout, env}) → {exitCode}`.
- The system prompt's only Unix-specific text is two guidelines gated on `hasBash` (`dist/core/system-prompt.js:62-73`); omit the bash tool and they don't render. Custom tools contribute their own `promptSnippet`/`promptGuidelines`.
- A custom `ToolDefinition` registers through the identical path the built-ins use (`_refreshToolRegistry` merges them into one registry with no privileged path).

**The Unix emulation is a large, bash-only island.** Roughly ~4,700 LOC of TS (WASI fs syscall table, process/fd tables, subprocess spawn shims, coreutils dispatch, memfs pipes), ~1,400 of which is worker-pool/spawn/relay machinery, plus 11.4 MB of WASM, fetch/build scripts, ~14 test files, the nested-worker gotcha, and the JSPI platform floor (WebView Chromium 137+). The fs tools (read/write/edit/grep/find/ls) bypass all of it — they go straight over Tauri IPC to Rust `fs_bridge`.

**The WASI roadmap is steep per-tool.** Planned shell capabilities each fight the platform: gitoxide-to-WASI needs custom host sockets (WASI p1 has none) for clone/fetch/push; ripgrep and sed/awk have no maintained WASI builds; findutils has "deep Unix syscall dependencies with no WASI equivalents"; CPython-on-WASI is pure-Python only; node/npm are out of reach entirely. The JS-world equivalents are dramatically cheaper: isomorphic-git uses `fetch` for transport, grep/glob are plain JS, and JSON/text manipulation is JS's home turf.

## Decision

Add a **`javascript` tool**: the LLM submits a program; it runs against an injected, capability-scoped host API (filesystem now, more later), with output returned as the tool result.

1. **Engine: QuickJS compiled to WASM** (`quickjs-emscripten`, **release SYNC** variant — corrected from the originally-planned asyncify release variant; see "Correction" below). The CSP's existing `wasm-unsafe-eval` permits it; no JSPI, no WASI, no preopens, no process table.
2. **Hosting: a dedicated engine worker** (not in the agent worker, not native). Spawned from the main thread via the existing `worker-tauri-host` relay (nested-worker ban), killed via `worker.terminate()` on timeout/abort, respawned lazily.
3. **Concurrency: worker-per-agent with a global cap**, not a checkout pool. One engine worker per agent session, lazily spawned, idle teardown, semaphore bounding total workers (subagent-ready). Within a session the tool is `executionMode: "sequential"`.
4. **Uniform interface:** the tool talks only to a `JsEngine` interface (`exec(code, {host, timeout, signal})`), so the engine and its hosting are swappable without touching the tool, prompt, or security layer — the same pattern as `BashOperations`.
5. **Evaluation phase:** the tool ships **alongside** bash first. Retiring the shell is a separate decision, taken after comparing the two on real tasks.

## Correction (Phase 1 Task 7): asyncify → sync variant + deferred-promise host calls

The plan originally specified `quickjs-emscripten`'s **asyncify** release variant, using `newAsyncifiedFunction` to make `fs.*` host calls look synchronous to the guest (per §2.2 of the spec). Task 1's spike (a single host call) passed in all environments it could reach and did not surface a problem.

Task 7's real end-to-end test (mock LLM → real worker → real engine worker → real cross-thread host-call relay, in both Node and a real browser) found that **`newAsyncifiedFunction` is broken for more than one sequential host call within a single `evalCodeAsync`**: the second (and any subsequent) call's completion crashes with `QuickJS: cannot handle error in suspended function ... QuickJSUseAfterFree: Lifetime not alive`, and the run never settles. Reproduced deterministically in plain Node with no browser/worker/Vite involvement at all — a minimal repro is two `await`ed calls to an asyncified function in the same script — and confirmed against the upstream project's own test suite, which has no test covering more than one sequential call to an asyncified function. A `javascript` tool that can only make one `fs.*` call per program is not viable; this is not a corner case, it's the common case (read-then-write is the whole point of the tool).

**Fix:** switched to the plain (non-asyncify) **release sync** variant. Host calls are now exposed as regular `ctx.newFunction`s that kick off the real (cross-thread) host call and return `ctx.newPromise(nativePromise)` — the "async on host, sync in QuickJS" deferred-promise pattern the library's own README documents and tests, as opposed to the asyncify pattern. The guest's overall completion is read via `ctx.resolvePromise()` + `runtime.executePendingJobs()` (pumped once after eval, and once per host-call settlement) instead of asyncify's suspend/resume. Guest-visible behavior is unchanged (`await fs.readFile(...)` etc. still works — it's a real Promise now, whereas before it merely looked like one).

**Consequence for this decision's own reasoning above:** point 3's "worker-per-agent, not a checkout pool" rationale partly cited asyncify's "one suspended execution per WASM instance" hard constraint as a forcing function. That constraint no longer applies — it was never a general QuickJS limitation, only a consequence of the (now-unused) asyncify build. Worker-per-agent remains the right design regardless, on the *other* grounds already stated here (kill-ability via a dedicated worker, no cross-agent kill collateral, future persistent-REPL-state readiness) — nothing else in this decision changes.

## Alternatives considered and rejected

### Blob-URL worker running the code as native JS (no engine)

`worker-src blob: 'self'` would allow it, and it's native-speed. Rejected: a same-origin worker is not capability-sandboxed — regardless of what API we inject, the guest can reach OPFS (session files), IndexedDB, and same-origin fetch. That silently abandons the "code-execution substrate gets only what we hand it" property the WASI shim established.

### Native QuickJS embedded in the Tauri process (e.g. `rquickjs`)

Genuinely attractive: direct host bindings into `fs_bridge` internals (fewer hops), built-in memory limits/interrupt handler, cross-platform, several times faster. Rejected for v1 on three grounds:

- **Engine-exploit containment.** LLM-generated code is semi-trusted (prompt injection via file contents is a live threat model). A QuickJS memory-safety bug exploited from guest JS becomes native code execution in the app process with full app permissions. The same bug inside a WASM instance can only corrupt its own linear memory and call the injected imports.
- **Kill-ability.** A guest wedged inside a native host call can't be force-terminated without killing the process; `worker.terminate()` is a guaranteed kill.
- **Test-layer uniformity.** `quickjs-emscripten` runs the same bytes in vitest (Node), Playwright, and the Android WebView. The native engine's real path is only exercisable in cargo tests and on-device — the "green unit suite, red Android suite" trap.

Revisit if profiling shows the tool compute-bound; the `JsEngine` seam makes the swap non-invasive.

### Jetpack JavaScriptEngine (`androidx.javascriptengine`)

Strong isolation (separate sandboxed process, V8-fast, OS-killable), and its binary message channel can carry an async fs API (promise-wrapped request/response with correlation IDs). Rejected for v1: Android-only (invisible to vitest/Playwright/desktop dev), adds a WebView-provider support floor, and dual-engine maintenance means behavioral divergence (ES features, error text, limits) that the LLM and the test matrix both feel. Kept as a **future `JsEngine` implementation** if performance demands it — the message-port fs bridge drops in behind the same host-API seam.

### Hosting the engine inside the agent worker (no dedicated worker)

Zero new worker machinery, and QuickJS's VM-level interrupt handler can still kill infinite loops at a deadline. Rejected: no hard kill (`terminate()` would take the whole agent down), user aborts mid-compute can't land until the next host-call await (the agent worker's event loop is blocked), and long guest computations add latency to all other RPC the agent worker serves.

### A checkout pool of anonymous workers (today's ToolPool shape)

Rejected in favor of worker-per-agent ownership. Two constraints force worker-per-concurrent-execution anyway: asyncify permits **one suspended execution per WASM instance**, and `terminate()` is per-worker, so shared workers mean cross-agent kill collateral. Given that, per-agent ownership is strictly better: it enables future persistent REPL state per session and eliminates the state-leak hazard of reusing a worker across agents. Pre-warming buys nothing (spawn + instantiate is ~tens of ms, absorbed into a tool call); a lazy spawn + global semaphore covers memory bounding.

## What this does NOT change

- **Rust remains the sole security boundary.** The guest's fs API routes through the same `fs_bridge` commands (and `enforce_approval` gates) as the read/write/edit tools. The engine adds a capability sandbox *in front of* that boundary, not a replacement for it.
- **bash stays** for now. No emulation code is removed in Phase 1; `bash.spec.ts` must stay green.
- Sessions/OPFS, Pi RPC, the mount registry, and the permission-gate architecture are untouched.

## References

- Bash-via-JSPI decision (the machinery this may eventually retire): [`2026-05-17-bash-on-android-via-jspi.md`](2026-05-17-bash-on-android-via-jspi.md)
- Storage architecture (why fs stays on `fs_bridge`, not OPFS): [`2026-05-17-storage-architecture.md`](2026-05-17-storage-architecture.md)
- A2UI decision precedent for "declarative vocabulary over arbitrary code on the main thread": [`../specs/2026-05-30-extension-ui-a2ui-design.md`](../specs/2026-05-30-extension-ui-a2ui-design.md) — the JS tool is the sanctioned, sandboxed exception for *worker-side* code execution, not a change to that main-thread rule.
