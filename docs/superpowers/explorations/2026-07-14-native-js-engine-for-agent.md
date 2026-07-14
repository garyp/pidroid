# Exploration: hosting the Pi agent in a native JS engine (instead of the WebView)

**Status:** Exploration only — no decision, no scheduled work. Records the analysis, the engine shortlist, the trigger condition, and the spike protocol so this doesn't get re-derived from scratch.

**Date:** 2026-07-14

**Related:**
- [`../decisions/2026-07-14-js-tool-quickjs-wasm.md`](../decisions/2026-07-14-js-tool-quickjs-wasm.md) — the *tool* engine decision. Nothing here changes it: QuickJS-in-WASM remains right for **untrusted** code inside the WebView. This doc is about the opposite trust profile.
- [`../decisions/2026-05-17-storage-architecture.md`](../decisions/2026-05-17-storage-architecture.md) — the OPFS-for-sessions compromise a native engine would reverse.
- [`../../architecture/foreground-service.md`](../../architecture/foreground-service.md) — the hidden-WebView service hosting this would eliminate.

---

## The question

The agent runtime (`pi-coding-agent`'s `AgentSessionRuntime`) currently runs in a Web Worker inside the Tauri WebView (or a hidden WebView hosted by `AgentService.kt` in service mode). Could it instead run in a native embeddable JS engine in the app process, talking to the Rust layer through direct host bindings? Would that be better?

## The trust-profile principle

The JS-tool decision established the frame: **untrusted, platform-poor code wants a capability-starved sandbox engine; trusted, long-lived, platform-hungry code wants a rich runtime.** The agent is the latter. It consumes streaming `fetch`/`ReadableStream` (SSE), `TextEncoder`/`Decoder`, WebCrypto, `MessageChannel` (Pi RPC), timers, `structuredClone`, OPFS sync access handles, and `WebAssembly` — ~49 uses across 15 files in `src/agent/`, plus 18 stub modules in `src/stubs/` that fake Node on top of those browser APIs. Any native engine starts with none of this. That asymmetry is why the tool got a bare engine and the agent did not — and why moving the agent is a **runtime-building project**, not an engine swap.

## What native hosting would buy

In rough priority order:

1. **Foreground service without the hidden WebView.** `AgentService.kt` hosts an invisible WebView purely to keep the agent alive in the background; the service transport still can't run bash end-to-end. A native-hosted agent in the service process is lighter and removes an entire fragile lifecycle. This is the headline prize and the likely trigger (see below).
2. **OPFS eliminated — and the storage compromise reversed.** Sessions live on OPFS only because `SessionManager` calls `fs.writeFileSync()` from a sync stack and a WebView worker has exactly one sync-write primitive. The storage decision explicitly accepted two costs: OPFS files are invisible to `adb pull`/file managers, and **OPFS writes bypass the Rust `fs_bridge` enforcement gate** (documented defense-in-depth regression). Native sync host bindings (JSI-style) let `writeFileSync` call straight into Rust: sessions land on the real filesystem, under `enforce_approval`, externally inspectable. Deletes `node-fs.ts`, `src/agent/fs-drivers/**`, the sync-handle priming contract, and the boot prune sweep (~1,400 LOC).
3. **No CSP.** User-supplied extensions (`new Function` loading) — currently broken on Android — just work. (Cheaper fixes exist inside the WebView: bundled factories already work, and semi-trusted extensions could run in the JS-tool sandbox engine. Not sufficient motivation alone.)
4. **No nested-worker ban, no `__TAURI_INTERNALS__` proxy machinery** (`worker-tauri-proxy.ts` / `worker-tauri-host.ts` relay layer).
5. **WebView-version independence for the agent** (the UI still needs the WebView regardless).

## What it would cost

1. **The platform layer (dominant cost, engine-independent).** Streaming fetch for SSE, timers + microtask policy, WebCrypto, encoders, streams, a MessageChannel equivalent for Pi RPC, console — built on host bindings and maintained forever. Engine choice changes this project's ergonomics, not its existence. Partial exception: the `deno_core` route ships maintained extension crates for much of it.
2. **A third stub target.** Upstream pi assumes Node; today's stubs retarget it to browser-worker APIs; a native engine is a third environment. The wire-shape/drift bug class the repo has already been burned by multiplies unless the browser target is *retired* at the same time (i.e., this is a migration, not an addition).
3. **Two-runtime split.** UI in the WebView + agent in the engine; Pi RPC becomes cross-process/cross-runtime IPC. (Service mode already forces this shape, so it's a cost partially paid.)
4. **Agent-side debugging moves off the WebView.** See CDP note below — narrower than it first appears.
5. **WASM support varies by engine.** In a native-agent world the bash WASI shell is presumed already retired (see the JS-tool phasing); the JS tool's sandbox would run as a natively-embedded capability-scoped engine (e.g. QuickJS via `rquickjs`) behind the same `JsEngine` seam, so WASM absence is acceptable — but it must be *planned* as part of the migration, not discovered.

### CDP / test-infrastructure note (correcting an earlier overstatement)

An earlier version of this analysis treated "the Android test infra is built on CDP" as a broad objection. That was overstated. The tests drive the app **through the UI WebView** — which remains a Tauri WebView with a CDP endpoint no matter where the agent runs — and through the main-thread test seam (`window.__pidroidTest`). None of that changes. What actually moves is only direct inspection of the agent context itself (the worker CDP target: its console stream, breakpoints in agent code), which would migrate to the engine's own inspector. Hermes ships a CDP-compatible inspector, so under the front-runner even agent-side debugging stays CDP-shaped. The residual work is test-plumbing (attach two inspectors instead of one), not an architecture loss.

## Engine survey

**Ruled out:**
- **nodejs-mobile** — conceptually ideal (pi is a Node package; the entire stub layer would delete), but rejected: effectively unmaintained, very large binary, and no credible iOS story. Not a foundation.
- **QuickJS-class runtimes** (bare QuickJS, txiki.js, LLRT) — right for the sandboxed tool, wrong for the whole agent: interpreter ceiling on a workload that parses SSE and JSONL continuously, and no WASM path.
- **Jetpack JavaScriptEngine** — evaluation-lifecycle design (heap caps, `onSandboxDead`, killable sandbox process) is wrong for a stateful days-long service, and it executes V8 *out of the installed WebView APK*, so it doesn't even escape the WebView dependency. Android-only besides.
- **J2V8** (unmaintained), **Bun/workerd** (not mobile-embeddable), **Rust-native engines** like Boa (not performance-mature).

**Shortlist:**

| | Perf (no JIT) | iOS | Android cost | Health | Debugging | Sync host bindings | WASM |
|---|---|---|---|---|---|---|---|
| **Hermes** | Good — AOT-bytecode interpreter designed for mobile; Static Hermes improving | First-class, and JIT-free is its *native* mode (not degraded) | ~2–3 MB, first-class | Very active (Meta; RN default) | **CDP inspector built in** | JSI, fast, sync | None |
| **JavaScriptCore** | Good (LLInt/baseline) | **System framework — 0 MB, Apple-blessed** | Community `jsc-android` builds; slowing since RN defaulted to Hermes | Engine very active; Android packaging is the risk | Safari inspector (needs a Mac) | C API, sync | Yes (JIT-less WASM support varies by OS version) |
| **V8** (`rusty_v8` / `deno_core`) | Best (JIT on Android; JIT-less mode exists for iOS) | Possible but unsupported territory | ~8–10 MB/ABI; we own the build | Very active; Deno doesn't target mobile | CDP native | Yes | Yes |

**Front-runner: Hermes.** Only engine that is simultaneously mobile-first on both platforms, small, JIT-free by design (iOS parity for free), aggressively maintained, CDP-debuggable, with fast sync host bindings (JSI) — which is exactly the primitive that dissolves OPFS. Known gaps: no WASM (acceptable per cost #5), and Rust↔JSI bindings are thin, implying a bounded C++ shim layer.

**Natural pairing to evaluate:** Hermes on Android + JSC on iOS behind one binding layer — the same per-platform-engines-behind-a-uniform-interface stance the JS-tool design already adopted (`JsEngine`). **V8/`deno_core`** stays on the table despite weight and the iOS question mark solely because Deno's extension crates are the only maintained off-the-shelf chunk of the platform layer.

## Trigger and spike protocol

**Do nothing until the trigger fires.** Trigger: the foreground-service hidden-WebView architecture becomes a top-tier pain — e.g. service-mode bash/JS-tool support is required and remains blocked, background reliability regressions accumulate, or the hidden WebView's memory cost matters on target devices.

**Then run this spike (1–2 weeks, throwaway code):**
1. Embed standalone Hermes in a Rust harness (C++ JSI shim; no Tauri integration yet).
2. Implement exactly three host bindings: sync `writeFileSync` → `fs_bridge`-shaped Rust fs; streaming fetch (SSE-capable) over reqwest; timers + microtask drain.
3. Run `pi-agent-core`'s `Agent` loop against the mock LLM (`PIDROID_MOCK_LLM` canned SSE), driving a scripted multi-turn session with tool calls.
4. Measure against the hidden-WebView baseline: binary size delta, SSE tokens/sec, memory (RSS) during a long session, session-write latency, agent-inspector attach workflow.
5. Deliverable: a decision doc — either "fund the platform-layer migration, here's the phasing" or "stay in the WebView, revisit trigger."

The spike answers the only question that matters — *is the platform-layer project worth funding?* — before any production code is written.

## Relationship to the JS-tool work

Independent and compatible. The JS tool's `JsEngine`/`JsHostApi` seams were designed engine-agnostic; in a native-agent world the tool's sandbox becomes a natively-embedded capability-scoped engine behind the same interface, and the tool, prompt, and security layers don't change. Nothing in this exploration blocks or is blocked by the JS-tool phases.
