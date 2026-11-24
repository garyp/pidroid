# PiDroid Next — Architecture Design

- **Date:** 2026-11-24
- **Status:** Draft for review
- **Branch:** `claude/fervent-cannon-lvas0s` (orphan branch; no code from the current PiDroid)

## 1. Intent

PiDroid Next is a rebuild of PiDroid: a personal AI assistant on the phone, aimed at power users.

**This design covers a solid, well-functioning agent that is easy to extend with custom abilities.** It does not plan specific abilities. Knowledge management, task tracking, finances and phone integrations are *examples* of what extensions will later add. They are used here only to sanity-check that the extension model can support them.

The app also extends itself. When the user wants a new feature, the agent builds it:

- **as an on-device TypeScript extension wherever possible:** live immediately, no rebuild;
- **as a change to the PiDroid repository** for low-level work an extension cannot do (new native capability, Rust/Kotlin/Dart changes). This produces a new app build.

**Why rebuild.** The current PiDroid has two structural problems:

1. **Its UI is derived from Pi Coding Agent's terminal UI.** It is a monospace transcript, with slash commands, settings-only model switching and telemetry footers. That is the wrong UI for an assistant.
2. **It runs a Node-oriented agent inside a WebView worker.** A large share of the code exists only to fight that choice:
   - Node stubs;
   - OPFS sync-handle priming;
   - worker↔main-thread Tauri IPC proxies;
   - a hidden overlay WebView in a foreground service, which needs the "display over other apps" permission;
   - base64-wrapped binary IPC;
   - pull-based streaming that works around Tauri Channel misrouting.

Two upstream developments make a cleaner design possible now:

- **Pi Durable** (`@earendil-works/pi-durable`, 1.6.0) is an embeddable, storage-agnostic agent harness. It commits every step before showing it and resumes after a crash.
- **A2UI 1.0** (2026-11-11) is a stable declarative agent→UI protocol. A2UI Express is a compact authoring format designed for small on-device models.

## 2. Goals, non-goals, anti-goals

### Goals

1. **Good assistant UX.**
   - The primary UI is agent-generated, persistent surfaces (task lists, budgets, forms, summaries) rendered natively through A2UI. Conversation is the input method, not the whole app.
2. **On-device and cloud models**, chosen per task. On-device is the default for private data.
3. **Strong security and sandboxing.**
   - Every side effect is a capability checked in Rust.
   - Secrets never enter JavaScript.
   - Agent-written code runs in a sandbox with no ambient authority.
4. **Skills** (agentskills.io `SKILL.md`) and **TypeScript extensions**. The agent can author extensions on device, which compile on device.
5. **Agent-driven code execution** in a sandbox:
   - Codemode: the model writes a script that calls tools;
   - scratch computation;
   - extension tests.
6. **Optimized for on-device models** on Tensor G5 or later: NPU first, prefix-cache reuse, small prompts, constrained tool calls.
7. **Durability.** Agent work survives process death, reboots and days-long waits (reminders, approvals, overnight syncs) with no user-visible loss.
8. **Portability later.** The core runs unchanged on Linux desktop (also the main test host) and later on iOS. Only the thin platform adapters are rewritten.

### Non-goals (for now)

- iOS and Linux desktop *apps*. The core must not preclude them, but no UI or adapter work happens for them yet.
- Devices other than Pixel 10 Pro and newer on the latest stable Android (17).
- A real Linux/bash environment. Nice to have; see §9.4.
- Compatibility with pi-coding-agent's extension API or session files. Pi Durable has its own extension API.
- Multi-user or multi-device sync. The design leaves room for it in §12.
- **Specific assistant abilities** (notes, tasks, finance, calendar, …). They come later as extensions and get their own designs.
- Over-engineering: anything not needed for a solid core is deferred, even if this document sketches where it would go.

### Anti-goals (failure even if it "works")

- **A chat transcript as the main screen,** or any UI that reads like a terminal.
- **Private data (finances, notes, contacts) silently sent to a cloud model.**
- **Security that depends on JavaScript behaving.** JS-side checks are UX, never the boundary.
- **An extension system so restricted that built-in features need private host hooks.** Built-ins must use the same public extension API as user and agent extensions. A gap a built-in needs is a gap in the API.
- **Background work that dies silently,** or that needs special permissions the user must grant by hand (e.g. overlay).

## 3. Constraints and facts this design rests on

| Fact | Consequence |
|---|---|
| Pi Durable is "Experimental. The API changes without notice between releases" (README, 1.6.0). | Pin exact versions. Keep all Durable calls behind one thin TypeScript module (`core/harness`). Run Durable's own conformance suites on every upgrade. |
| Pi Durable ships portable SQLite/JSONL storage cores that need only an async `SqliteDatabase` facade (`exec/run/get/all/transaction/close`). It also has `registerStorageConformance` / `registerEnvConformance` test suites. | Storage is Rust SQLite behind that facade. No IndexedDB, no OPFS. |
| Pi Durable's tools touch files and processes only through a host-supplied `ExecutionEnv`. | Rust owns the file system, and the agent's view is a virtual FS. |
| `pi-durable` depends on `diff`, `chord`, `pi-ai`, `pi-schema`, `pi-codemode`, `pi-telemetry` and `@silvia-odwyer/photon` (WASM image library). Node is the declared engine, but browser and Cloudflare are first-class targets. | Expected to run on a non-Node JS host given standard Web APIs (unverified; spike 0.1). Photon needs WebAssembly. The `/images`, `/images/node` and `/images/cloudflare` exports *suggest* a pluggable image seam where native image ops could be plugged in. This is inferred from export names only; verify in spike 0.1. |
| `pi-codemode`'s portable sandbox (`InlineCodemodeSandbox`) runs QuickJS compiled to WASM (`quickjs-wasi`). | If the JS host has no WebAssembly, provide a native codemode sandbox. See §6.3. |
| V8 for Rust (`rusty_v8`/`v8` crate 152.x) publishes **no prebuilt Android libraries** in any release checked (130–152). iOS and Linux prebuilts exist. | Using V8 on Android means building V8 from source. This drives the JS-engine spike in §6.2. |
| A2UI 1.0 renderers: `a2ui_flutter` 0.5.0 (1.0 ✓), `@a2ui/react` 0.16 (1.0 ✓), AndroidX Compose (0.9.1 only). The agent SDK `@a2ui/agent` 0.2.1 (TS) compiles A2UI Express into wire JSON, streaming. | Flutter UI with the official renderer. The TS agent SDK runs inside the agent host. |
| A2UI Express: about 63% fewer output tokens than direct JSON, same pass@1 in the project's benchmark, designed for Gemma 4 E2B/E4B. There is no official constrained-decoding grammar, but there is an ANTLR grammar. **Conflicting latency evidence:** Google claims up to 3× lower latency. An independent write-up (unverified, possibly outdated) measured Express *slower* (median ~9.3 s vs 5.5 s), attributed to compiling only complete replies. The TS SDK now has a streaming Express parser. | Default inference format for on-device models, **subject to spike 0.4**, which compares streaming latency against direct JSON. |
| AICore / Gemini Nano 4 (ML Kit Prompt API) is beta and refuses inference unless the app is the top foreground app. It fails from a foreground service with `BACKGROUND_USE_BLOCKED`. | AICore can never be the engine for background agent work. It is at most an optional foreground fast path, and is deferred. |
| LiteRT-LM (0.20) runs on the Tensor G5 NPU on a Pixel 10 Pro (verified in branch `claude/gemma4-npu-runtime-bundle-pmgxoq`). It needs the bundled `libLiteRtDispatch_GoogleTensor.so`, plus `<uses-native-library android:name="libedgetpu_litert.so">` in the manifest; without that entry the process aborts instead of falling back. It has a C API on all platforms since 0.16. | LiteRT-LM is the primary on-device engine. |
| llama.cpp integration exists, done in pure Rust (branch `claude/local-llm-llama-cpp-2f5ksi`): CPU only, GGUF, an `extern "C"` shim over `common_chat_*` for template-derived tool parsing. A grammar rejection calls `abort()` and kills the process. | Secondary engine for GGUF-only models. Grammar-constrained decoding stays off for it. |
| Android 17 per-app memory limiter: over the limit, anonymous pages go to zRAM and the app can then be killed (`MemoryLimiter:AnonSwap`). The limit cannot be queried at runtime, and no per-tier numbers are published. AICore reserves about 3.4 GB on Pixel 10 (unverified for the Pro). Gemma 4 "E2B" is 4.6B total parameters, so budget RAM against the full size. One unverified source puts device RAM needs at ~8 GB for E2B and ~12 GB for E4B. | **Estimated** budget of 4–6 GB for model + KV + runtime, to be replaced by the spike 0.3 measurement. Memory-map weights (file-backed). One loaded model at a time. E4B is conditional on spike 0.3. |
| AVF/Microdroid VMs are `@SystemApi`, so third-party apps cannot create them. | No real Linux sandbox. Sandboxing is in-process (interpreter / WASM) plus optional `isolatedProcess` services. |
| Distribution: sideloaded via **Obtainium** (installs from GitHub releases) for now. The user is the main user; later public release to power users (Obtainium/GitHub, possibly F-Droid or Play). | No in-app installer. Keep permissions to what a later public release can justify. Avoid Play-hostile features in the core. |
| Android forbids executing files written to app data (W^X since API 29). | All native code ships in the APK. On-device extensions are JS only. |

## 4. Approaches considered

All three share the same core (§5): a Rust core embedding a JS engine that runs Pi Durable, owning storage, policy and models. They differ in the UI shell.

| | A. Flutter + Rust core **(chosen)** | B. Tauri 2 + web UI + Rust core | C. Jetpack Compose + Rust core |
|---|---|---|---|
| A2UI renderer | `a2ui_flutter` 0.5.0, protocol 1.0 | `@a2ui/react` 0.16, protocol 1.0, most mature | AndroidX Compose renderer, **0.9.1 only** |
| Android UX | Native-feeling, Material 3 | WebView; less native | Best |
| iOS / Linux later | Same UI code | Same UI code (WKWebView / WebKitGTK) | Compose Multiplatform + community renderer; Linux via JVM |
| Reuse of current code | Rust logic and Kotlin plugins port; UI is new | Highest (Tauri plugins drop in) | Rust/Kotlin port; UI new |
| Languages | Dart, Rust, TS, Kotlin | Rust, TS, Kotlin | Kotlin, Rust, TS |

**Why A.** The app's main job is rendering agent-generated UI well. Flutter is the only option that has:

- the official renderer on protocol 1.0;
- a native-feeling Android UI;
- a cheap path to iOS and Linux.

Once the agent no longer lives in a WebView, Tauri's main advantage is gone. B saves one language (Dart). The user chose A while noting the polyglot cost, so the table below keeps each language's job narrow to contain it.

**Containing the polyglot cost.** Each language has exactly one job:

| Language | Job | Who usually writes it |
|---|---|---|
| TypeScript | Pi Durable integration, all features as extensions, agent-written code | The agent |
| Rust | Security boundary, storage, model engines, JS host, networking | Repo changes only |
| Dart | Shell chrome, A2UI renderer, custom catalog components | Rarely, once the renderer is done |
| Kotlin | Thin Android adapters: foreground service, alarms, downloader, keystore, device-capability providers | Rarely |

Cross-language boundaries are generated from schemas, never hand-written:

- Dart↔Rust: `flutter_rust_bridge`.
- TS↔Rust: one capability schema, generating Rust structs and TS `.d.ts`.
- Rust↔Kotlin: a single `device_call(provider, op, json)` JNI entry point whose provider/op schemas are generated from the same capability schema. The few lifecycle JNI calls (service start/stop, alarms, keystore) are a fixed, hand-audited list. This is the one exception to "generated".
- Agent↔UI: A2UI's own JSON Schemas.

Agent-written code uses the same TypeScript, transpiler and type definitions as extensions. It only runs in a stricter sandbox, so there is no fifth stack.

## 5. Architecture overview

```
┌──────────────────────────── Android app process (app.pidroid) ─────────────────────────────┐
│                                                                                            │
│  Flutter UI (Dart)                          Kotlin platform adapters                       │
│  ┌──────────────────────────────┐           ┌───────────────────────────────────────────┐  │
│  │ Shell: Home · Inbox ·        │           │ AgentForegroundService (specialUse)       │  │
│  │ Conversations · Settings     │           │ Alarms / WorkManager → wake core          │  │
│  │ Composer (everywhere)        │           │ Keystore (secret wrapping key)            │  │
│  │ a2ui_flutter + PiDroid       │           │ Device providers: calendar, contacts,     │  │
│  │   catalog components         │           │   notifications, share-in, intents, SAF,  │  │
│  └──────────────┬───────────────┘           │   location                                │  │
│                 │ flutter_rust_bridge        │ Downloader (UIDT, :downloader process)    │  │
│                 │ (typed streams)            │ [fallback] LiteRT-LM Kotlin host          │  │
│                 ▼                            └──────────────────▲────────────────────────┘  │
│  ┌──────────────────────────────── Rust core (pidroid-core) ────┼───────────────────────┐  │
│  │  UI gateway: A2UI messages out / actions in; harness views   │ JNI (small, audited)  │  │
│  │  Capability broker + policy engine + approval store + audit  │                       │  │
│  │  Storage: SQLite (Durable facade, extension DBs, FTS, vectors)                       │  │
│  │  VFS (mounts, path canonicalization)  · Net egress (origin policy, SSRF filter,      │  │
│  │     secret injection)                  · Secrets (keystore-wrapped)                  │  │
│  │  Model engines: LiteRT-LM (C API; NPU/GPU/CPU) · llama.cpp (CPU, GGUF) · cloud       │  │
│  │     passthrough                                                                      │  │
│  │  TS toolchain: oxc transpile + module loader                                         │  │
│  │  ┌──── JS host (one runtime; engine chosen by Phase-0 spike) ─────────────────────┐  │  │
│  │  │ Context "core":  Pi Durable Harness · pi-ai · @a2ui/agent · core extensions    │  │  │
│  │  │ Context per extension: capability-scoped host object, own identity             │  │  │
│  │  └────────────────────────────────────────────────────────────────────────────────┘  │  │
│  │  Sandbox runtimes (separate, memory/time-limited): codemode · scratch · ext tests    │  │
│  └──────────────────────────────────────────────────────────────────────────────────────┘  │
└────────────────────────────────────────────────────────────────────────────────────────────┘
```

Key properties:

1. **The agent runs in Rust-owned threads, not a WebView.** The foreground service only keeps the process alive. With the Flutter engine detached (app closed), the agent keeps working.
2. **The UI is a viewer.** It holds no agent state. On attach, it opens harness observations and the current A2UI surfaces from the core. Killing and restoring the UI loses nothing.
3. **Rust is the only boundary.** JS (core and extensions) can only do things by calling host functions. Each call carries the caller's principal (core, extension X, sandbox run Y), and the broker checks it.
4. **The core is platform-neutral.** Everything above the Kotlin adapters builds and runs on Linux, with adapters stubbed or desktop-backed. Most tests and a CLI run there.

## 6. Components

### 6.1 Process and lifecycle

- **One app process** for UI, core and JS host. The existing UIDT downloader keeps its separate `:downloader` process (a Task-Manager "Stop" kills the job's process).
- **Foreground service:**
  - Type `specialUse`. My call: `dataSync` has a daily time cap since Android 15, and the agent can run long. Justification text in the manifest.
  - Started when the harness has runnable work; stopped when the task graph is idle.
  - No overlay, no hidden WebView.
- **Wakes:**
  - Pi Durable sleeps (reminders, retry backoff, "check again tomorrow") are mirrored into Android alarms through a host `onWake`/alarm callback, the same pattern Durable documents for evictable hosts.
  - **Every wake that may need the foreground service is an exact alarm** (`setExactAndAllowWhileIdle`, or `setAlarmClock` for user-visible reminders). Since Android 12 a WorkManager job or poll cannot start a foreground service from the background, but exact alarms (and notification-action taps) are exempt.
  - Use `USE_EXACT_ALARM`: it is fine for sideloaded/Obtainium builds. Revisit (`SCHEDULE_EXACT_ALARM`) only if the app ever goes to Play.
  - Under Doze, allow-while-idle alarms are rate-limited (roughly one per ~9 min per app). The core therefore **coalesces** all due Durable sleeps into one alarm at the earliest deadline, and backoff retries bunch onto the same wake.
  - WorkManager only runs short maintenance that never needs the foreground service (catalog refresh, index compaction).
  - On wake the core opens storage, calls `harness.resume()`, starts the foreground service if work is runnable, and stops it when idle.
- **Process death mid-turn** is Durable's job: an interrupted model request counts as a failed attempt and is retried, and tool calls are journaled. Codemode scripts replay deterministically *if* our native codemode sandbox meets `pi-codemode`'s replay contract. That is a spike 0.1 criterion, not yet a fact.
- **Boot:** a `BOOT_COMPLETED` receiver re-arms the next alarm only (cheap). The core does not start until a wake is due.
- **Single writer:** one process owns the SQLite storage. The UI never opens it directly.

### 6.2 JS host

**Responsibility:** run Pi Durable, pi-ai, `@a2ui/agent` and extensions with a standard-ish Web API surface backed by Rust:

- `fetch` and streams;
- `TextEncoder`/`TextDecoder`;
- `URL`;
- `AbortController`;
- timers;
- `crypto.getRandomValues` / `randomUUID` / `subtle.digest`;
- `structuredClone`;
- `queueMicrotask`.

No Node built-ins are exposed to extensions. Pi packages are pre-bundled at app build time, and any Node imports are aliased to small Rust-backed shims there, not at runtime.

**Engine decision (Phase 0 spike).** The engine sits behind a Rust `JsHost` trait. Two candidates:

| | **QuickJS-ng via `rquickjs` 0.14 + LLRT modules (`llrt_modules`, Rust impls of fetch/streams/crypto etc.)** | **V8 via `v8`/`deno_core`, built from source for Android** |
|---|---|---|
| Android build (V8 prebuilt check: `librusty_v8_release_aarch64-linux-android.a.gz` returned 404 for releases v130, v137, v140, v145, v150 and v152.2.0, while the iOS and Linux assets exist) | `rquickjs`: plain C via `cc`, trivial. `llrt_modules` on Android: **unverified** (TLS/crypto deps); spike 0.1. Fallback: our own Rust-backed `fetch`/crypto/streams shims. | No prebuilts; V8-from-source with GN + NDK (hours, heavy CI) |
| Speed | Interpreter; fine for an I/O-bound agent loop, slow for heavy compute | JIT; fast |
| Memory | Small (MBs), which matters with a 4–6 GB model budget | Tens of MB per isolate baseline |
| WebAssembly | None, so Photon and `quickjs-wasi` codemode need native replacements | Yes |
| Isolation | Separate `Runtime`s = separate heaps; contexts share a heap | Isolates; strong in-process isolation |
| iOS later | Works as-is (no JIT needed) | Jitless only |
| Maturity of Web API layer | `llrt_modules` is 0.8.1-beta | `deno_*` extensions are mature |

**Recommendation going into the spike: QuickJS-ng.** The agent loop spends its time waiting on models and I/O. Memory headroom and build simplicity matter more than JIT speed, and iOS works unchanged. Choose V8 only if the spike shows any of these:

- Pi Durable (or its deps) needs a language feature QuickJS-ng lacks;
- turn overhead with a realistic extension set exceeds about 50 ms;
- the native codemode sandbox cannot satisfy `pi-codemode`'s determinism and replay contract.

**On-device TypeScript:**

- `oxc_transformer` (0.160; Rust) strips types and lowers syntax. My call over swc: smaller, faster, simpler API; swc is an acceptable substitute.
- A Rust module loader resolves relative imports and an import map:
  - `@pidroid/sdk` (the extension SDK);
  - `@a2ui/agent`;
  - selected pure-ESM packages vendored into the app.
- Transpile output is cached by content hash.
- Type-checking is **not** part of the safety story (see §8.3).

**Broker-backed network APIs are mandatory.** `llrt_modules` ships its own networking. Its `fetch` (and any socket/TLS module) must be **excluded or replaced** with a `fetch` implemented on the Rust egress layer (§6.4). Otherwise origin policy, SSRF filtering, secret injection and the model-egress token check are all bypassed. Also check `llrt_modules`' pinned `rquickjs` revision against 0.14.

**Performance:** precompile the bundled core (Pi + SDK) to engine bytecode at build time (QuickJS bytecode or a V8 snapshot). Proposed target, my call: core boot under 300 ms; measure in spike 0.1.

### 6.3 Sandboxing tiers

Every JS principal gets a host object exposing only the capabilities it was granted (§7). Tiers differ in how much they are trusted to *behave*, not in what they can *do*. That is always the broker's call.

| Tier | Runs | Where | Limits |
|---|---|---|---|
| 0 Core | Pi Durable, pi-ai, A2UI agent SDK, host glue | JS host, core context | Trusted code from the APK |
| 1 Extensions (built-in, user, agent-authored, once enabled) | Extension modules | JS host, **one context per extension**. Cross-extension calls only via the harness registry. | Capabilities from the approved manifest; CPU-time watchdog per call |
| 2 Sandbox runs | Codemode scripts, scratch computation, extension test runs, unapproved extension code | **Separate JS runtime per run**, heap and time limited, deterministic clock and RNG where codemode needs replay | No capabilities except the tool proxies the run was given; no network unless an explicit `fetch` tool is passed in |
| 3 (later, optional) | Heavy or foreign code (Pyodide, just-bash, WASM tools) | Two separate options, to choose later. **(a)** Jetpack `JavaScriptSandbox`: V8 with WASM, running in WebView's own sandboxed process; depends on the WebView provider supporting it. **(b)** Our own `isolatedProcess` service (separate UID, no permissions) hosting a native runtime. | OS-level isolation; message-passing only |

**Requirement for the builder:** an extension must not be able to obtain another principal's host object or capability handles. With QuickJS this means each extension's context is created with its own bound host functions, and cross-context values are copied, not shared. If that proves impossible within one runtime, give each extension its own runtime. They are cheap in QuickJS.

**Codemode:** use Pi Durable's `codemode` extension with a PiDroid `CodemodeSandbox` implementation backed by a Tier-2 runtime. If the chosen engine has WASM, `InlineCodemodeSandbox` can be used directly instead. Codemode is the default way the agent chains tools on cloud models. Benchmark on local models before defaulting it there (small models may do better with direct tool calls).

### 6.4 Capability broker and policy (Rust)

All side effects are capabilities:

- `fs:<mount>:{read,write}`
- `net:<origin>`
- `secret:<name>:inject` (never read)
- `db:<namespace>`
- `device:<provider>.<op>` (e.g. `device:calendar.read`, `device:notify.post`)
- `model:<provider|local>`
- `ui:surface`
- `install:extension`
- `repo:<remote>`

**Grants:**

- An extension manifest *declares* the capabilities it wants. The user approves them at enable time, shown as plain language plus a diff since the last version.
- Runtime approvals have lifetimes: once / this conversation / always.
- A tool call needing approval becomes a Pi Durable `beforeTool` hook that **sleeps on a signal**. The approval request is durable: it survives process death and is shown in the Inbox and as a notification with Approve/Deny actions, and the answer delivers the signal.
- Approved arguments are frozen at approval time (lesson from the current permission gate: check-then-use gaps).
- The gate **fails closed.**

**Where enforcement lives (my call):**
- *Capabilities* are the enforcement unit. Rust checks every host call against the calling principal's grants. A tool call is a UX unit, not a security unit.
- When a tool needs a capability its principal lacks, the host call fails with `NeedsApproval{capability, scope}`. The SDK turns that into a Durable signal-sleep, and the user's answer creates a Rust grant scoped to that exact capability + argument constraints (e.g. `net:https://api.example.com` once, or `fs:/files:write` for path `/files/report.md`).
- Because the grant is created and checked in Rust against the actual host-call arguments, there's no need to trust JS to freeze anything.
- `beforeTool` hooks remain for UX-level confirmation of high-impact *tools* (e.g. "send email"). Those confirmations also create single-use Rust grants, never JS flags.

**Approval UI is not agent-authored:**
- Approval cards are rendered by a fixed Dart component, from Rust-owned data: capability, scope, requesting principal, and a description generated by Rust from the capability schema, never from agent text.
- Agent-authored A2UI cannot render, imitate or trigger approvals. Approval answers go through a dedicated UI→core channel bound to a pending-approval id, not through A2UI actions or `functionCall`s.
- The agent may add an *explanation* field, shown visibly marked as "the agent says".

**Secrets:**

- Stored in SQLite, encrypted with an AES key held in Android Keystore (StrongBox where available).
- Replaces Stronghold: no Argon2 30 s saves, no vendored patches.
- JS never sees a secret value. Outbound requests declare `secret:<name>` and Rust injects the header at egress. OAuth token refresh happens in Rust.
- **pi-ai providers expect an API key in JS** and some branch on its form (e.g. Anthropic OAuth tokens vs API keys use different headers).
  - JS gets a **typed placeholder** per credential (e.g. `pidroid-secret:anthropic:oauth`) that preserves the information pi-ai branches on.
  - Rust's egress layer replaces the placeholder wherever it appears in headers and rewrites provider-specific headers where the real token type requires it.
  - Per-provider egress adapters live in Rust and are covered by tests against recorded requests.

**Network:**

- All egress goes through Rust (`reqwest`/`hyper`):
  - per-origin policy;
  - manual redirect handling with re-check per hop and credential stripping across origins (ported from current `net_fetch.rs`);
  - **SSRF filtering**: private, loopback and link-local ranges blocked unless explicitly granted. This is a gap in the current app.
- Streaming responses use the normal `ReadableStream`. There is no WebView IPC to work around.

**Data sensitivity and model routing (privacy labels, v1 = guard against mistakes, not a hard boundary):**

- Mounts, extension databases and device providers carry a **sensitivity label** (`public`, `personal`, `financial`, `secret`).
- A conversation's context accumulates the highest label of anything read into it.
- The broker refuses `model:<cloud>` requests for a context above the user's per-label cloud policy (default: `personal` and above stay on-device; the user can relax per label or per conversation).
- This is enforced in Rust at the model-request boundary. A plain `fetch` from pi-ai carries no conversation identity, so the binding must be explicit:
  - A Durable `beforeProviderRequest` hook asks Rust for a short-lived, per-conversation **egress token**.
  - Rust mints the token only if the conversation's label permits that provider.
  - The hook attaches the token to the request.
  - Rust's egress layer refuses any request to a model-provider host without a valid token for that host.
  - The token is bound to conversation and provider, expires quickly, and is unusable from extension principals.
  - Tested in Phase 2: a labelled conversation's model requests can't reach a cloud provider.
- **Deliberately out of scope for v1:** labels travelling with data through storage (taint tracking), and label checks on non-model egress (extension `net:` grants, codemode `fetch`). Those only matter against a prompt-injected agent or malicious extension; capability grants and approvals are the v1 defence there. Revisit if the app is published widely.

**Audit:** every grant, denial, approval and egress is appended to an audit table, viewable in Settings → Activity.

### 6.5 Storage and data

- **One SQLite database per concern** under app-private storage:
  - `harness.db`: Pi Durable, via its portable SQLite core over a Rust facade. WAL, `synchronous=NORMAL`, matching Durable's own Node adapter.
  - `ext/<name>.db`: each extension's private database, via `db:<namespace>`.
  - `policy.db`: grants, approvals, audit, secrets.
- **Extensions keep their own data in their own databases and files, not in conversation documents.** User data must outlive conversations and be exportable.
- **VFS mounts** (Rust, ported from `fs_bridge.rs` canonicalization + `mount/` registry):
  - `/files`: user-visible documents, exportable;
  - `/inbox`: share-target drops;
  - `/workspace`: agent scratch;
  - `/extensions`: extension sources, write needs `install:extension`;
  - `/shared`: user-picked SAF trees, per-grant.
  - Pi Durable's `ExecutionEnv` is implemented on this VFS. `exec` returns "unsupported" in v1, or routes to the Tier-3 just-bash runtime later.
- **Search/embeddings:** deferred. A future extension (or core feature) can add FTS and an on-device embedding model. It would need its own small memory allowance.

### 6.6 Models

Rust `ModelEngine` trait, ported from the llama.cpp branch's `LocalLlmEngine`:

- `load` / `generate` (streaming, tool calls, optional constraint) / `cancel` / `unload` / `status`;
- one engine loaded at a time under a lock (memory).

| Engine | Use | Notes |
|---|---|---|
| **LiteRT-LM** (C API from Rust) | Primary on-device engine; Tensor NPU → GPU → CPU fallback | Manifest `<uses-native-library>`; dispatch `.so` bundled; `useLegacyPackaging` for NPU libs; 16 KB page alignment. Use session clone (copy-on-write KV, <10 ms) for prefix reuse and for forks/subagents. **Spike:** confirm the C API reaches the Tensor NPU. If not, port the existing Kotlin host (`LiteRtLmEngineHost.kt`) behind the same trait over JNI. |
| **llama.cpp** (pure Rust + chat shim, from branch) | GGUF-only models, desktop/Linux, testing | CPU only on Android. Grammar off (abort hazard). Pin GGUFs by HF revision SHA (templates get broken in place upstream). |
| **Cloud** (pi-ai providers) | Large tasks, low-sensitivity contexts, repo work | All via Rust egress with secret injection. OAuth flows (Anthropic, Google) ported from `src/oauth/` logic, token exchange in Rust. |
| AICore / Gemini Nano 4 | Deferred; foreground-only fast path at most | Background use is blocked by the OS. |

**Exposure to Pi:**

- Local engines register as a pi-ai provider (`pidroid-local`) implemented in TS over a host call. The provider streams engine events into pi-ai's stream format, and **always settles the stream with an error** if the engine fails before any event (existing lesson: otherwise the loop hangs).
- A **router** picks the model per request from: the conversation's sensitivity label (§6.4), the task's declared needs (tool count, context size, vision), user preference, and current memory/thermal state.
- The integration point is Durable's `beforeProviderRequest` hook and/or the `pidroid-local` / router provider itself. Pi coding-agent's "virtual models" are a coding-agent feature. Check whether Durable exposes anything equivalent, but don't plan on it.

**Concurrency (my call):**
- Any number of Durable tasks may be runnable, but local inference is **one queue** in Rust:
  - foreground (user is looking at the conversation or surface) preempts at the next token boundary;
  - background requests wait;
  - preempted generations resume from their LiteRT session clone.
- Background tasks fall back to cloud only if the conversation's label and the user's setting both allow it. Otherwise they wait.

**On-device optimization rules (carried lessons plus new ones):**

1. **Stable prompt prefix.** System prompt, then tool/catalog definitions in deterministic order, then conversation. Anything volatile (time, location) goes in the latest user turn, not the system prompt.
2. **Prefix reuse is keyed by Durable conversation + generation.** Use LiteRT session clone/restore rather than re-deriving prefix deltas from message lists. Keep the current "prefix-delta" logic only as a fallback.
3. **Canonicalize history yourself.** Templates that drop `<think>` on replay (Qwen3.5) break token-prefix reuse (measured `keep=0` on the llama branch). Either render history with thinking stripped at generation time too, or disable thinking for multi-turn local tool loops.
4. **Only use Jinja-template-preserving model artifacts.** Stripped templates ignore `enable_thinking` and emit tool calls as plain text.
5. **Small tool surface.** Pi Durable deferred tools + `tool_search` so a local model sees about 5–10 tools, not 50.
6. **A2UI Express with small catalogs** (§6.7). Prefer **templates/macros** for recurring surfaces, so the model fills data, not structure.
7. **Constrained decoding for tool calls on LiteRT** (JSON schema / grammar on the tool payload). Off on llama.cpp.
8. **Compaction tuned per model.** Durable has compaction; per-model compaction budgets are a coding-agent feature, so if Durable lacks them, set compaction thresholds per model in the router. Default KV cache sized for 8–16K context; measure against the spike 0.3 budget.
9. **App-side stop-token scanner** for artifacts with wrong stop tokens. Cancel to purge the KV cache.
10. **Probe backends once and cache the result** (each failed backend init costs about 10 s).

**Model catalog:**

- Signed JSON shipped with the app, updatable via a pinned URL.
- Per-entry runtime, hardware variant, HF revision pin, SHA-256, size, context window, capabilities.
- Downloads go through the existing UIDT downloader.
- Initial picks:
  - Gemma 4 E2B (NPU build for G5) as the default local model;
  - Gemma 4 E4B if the memory spike allows;
  - Qwen3.5 2B/4B as alternates;

### 6.7 UI (Flutter)

**Shell, my proposal** (the visual design gets its own pass with mockups before Phase 1 UI work):

- **Home:** a board of pinned A2UI surfaces, arranged by the user and proposable by the agent or extensions.
- **Inbox:** everything needing the user — approvals, agent questions, finished background work, failures. Notifications deep-link here.
- **Conversations:** history list with search. A conversation view shows turns as compact cards with A2UI surfaces inline. Tool activity is collapsed into one expandable "what I did" row per turn, not a transcript dump.
- **Composer:** available on every screen as a bottom sheet. Text, voice, image/file attach, share-in. The model picker and privacy indicator (local/cloud, current label) are in the composer, not buried in Settings.
- **Settings:** models and downloads, extensions (enable, capabilities, versions, rollback), permissions and activity log, accounts.

**Rendering:**

- `a2ui_flutter` (official, protocol 1.0), **not** `genui`. `genui` (0.10.x, alpha) now sits on `a2ui_core`, and how the two relate going forward is unclear; re-check at Phase 1. Use it with the Basic Catalog, plus a **PiDroid catalog** of Dart components that starts small (e.g. Markdown, FileCard) and grows as abilities need it.
- Extensions cannot ship Dart. They compose catalog components, and new components are a repo change (§8.4).
- **Transport:** core → UI is a typed stream (`flutter_rust_bridge`) carrying A2UI messages per surface plus harness observations (conversation entries, task graph, inbox). UI → core carries A2UI `action` events and `functionCall`s, composer submissions, and approval answers.
- **Surfaces persist as snapshots (my call):** each surface's latest rendered A2UI state is a Durable document. Home renders snapshots immediately, without loading extensions or a model.
  - The owning extension refreshes a surface when its data changes, on a schedule, or when the user opens it.
  - The surface shows its "as of" time when older than its declared freshness.
  - Live data-bound views are possible later via A2UI data-model updates from the extension, without regenerating structure.

**Agent side:**

- `@a2ui/agent` (TS) runs in the core JS context.
- Express is the default format for on-device models. For cloud models, the format is chosen by spike 0.4: Express if its streaming latency is at least on par, otherwise direct JSON.
- The SDK's validate-and-repair loop feeds errors back to the model.
- Its Node `fs`/`path` imports (catalog loading, skills) are replaced at bundle time; catalogs come from the host.

### 6.8 Extensions and skills

**Extension package:**

- A directory with `pidroid.extension.json`: name, version, description, entry, declared capabilities, catalog templates, settings schema, sensitivity labels of the data it owns.
- Multi-file TypeScript (ES modules), importing only `@pidroid/sdk`, `@a2ui/agent`, vendored packages and its own files.
- The SDK wraps Pi Durable's `defineExtension({tools, sections, hooks, wraps, tasks})` and adds:
  - typed host capabilities (`ctx.fs`, `ctx.db`, `ctx.net`, `ctx.device.*`, `ctx.ui.surface()`);
  - scheduled tasks;
  - settings;
  - A2UI templates.

**Built-ins are extensions** (in v1: skills loader, model-router policy, basic file tools, device-capability tools). They live in `extensions/` in the repo and are bundled into the APK, but use only the public SDK. If a built-in needs something the SDK lacks, the SDK grows. There is no private path.

**Skills:**

- agentskills.io `SKILL.md` directories under `/skills`.
- A built-in Skills extension indexes names and descriptions into a prompt section and loads bodies on demand via a tool.
- Skills may reference extension tools.
- Skill files are data. They grant nothing.

**Hot reload:** the Pi Durable registry is mutable at runtime. Enabling, updating or rolling back an extension swaps it in without restarting the harness. Conversations store extension names, so in-flight work resumes with the new version (Durable reports `task_outdated` if a task kind vanished).

### 6.9 Device capabilities (Kotlin adapters)

Each Kotlin adapter is a capability provider with a schema, exposed to the broker through one JNI dispatch entry point (`device_call(provider, op, json) -> json`). It is the same shape on iOS later (Swift).

v1 providers (what the core itself needs):

- notifications (post with actions, used for approvals and Inbox);
- share-in (intent filter → `/inbox` + Inbox item);
- intents-out (open URL/app, share-out via FileProvider `content://`; never Intent extras over 1 MB);
- SAF folder grants.

Later providers (calendar, contacts, location, clipboard, notification listener, …) are added as abilities need them. Each one is a repo change adding a Kotlin provider and its capability schema.

**JNI rules carried over:**

- Resolve app classes via the cached app class loader (`find_app_class`), never `FindClass` from a Tokio thread.
- Clear pending Java exceptions before detaching.
- R8 keep rules for JNI-only methods.

### 6.10 Observability and diagnostics

- `pi-telemetry` spans and Durable `onReport` go to a local ring-buffer table.
- Settings → Diagnostics shows the task graph, recent spans, model load/backends, memory, and the audit log.
- No telemetry leaves the device.

## 7. Security model summary

| Threat | Control |
|---|---|
| Prompt injection makes the agent exfiltrate data | Rust egress policy per origin; sensitivity labels block cloud models and unapproved origins for labelled contexts; approvals for new origins; audit |
| Malicious or buggy extension | Declared capabilities approved by user; per-extension context/runtime and principal; Rust checks every call; hash-pinned enablement (`extension_pins`); versioned rollback |
| Agent-written code misbehaves | Tier-2 runtime with no ambient capabilities, heap/time limits; tests run there before any enable |
| Secret theft via JS | Secrets never enter JS; injected at egress; Keystore-wrapped at rest |
| SSRF / local network probing | Private-range filtering by default |
| Path traversal / symlink escape | Rust VFS canonicalization + leaf re-check (ported) |
| Exported file leaks vault | FileProvider paths limited to the exports cache (never `root-path`) |
| Compromised UI | UI has no capabilities; it can only send A2UI actions and approval answers, and approval answers are bound to a pending approval id |

The JS-side permission gate of the current app is replaced. Approvals are requested via typed host errors, rendered by a fixed non-agent component from Rust-owned data, and recorded and enforced in Rust (§6.4).

## 8. Self-modification

### 8.1 Loop for an on-device extension

1. User asks for a feature. The agent (normally a cloud model for authoring, subject to the sensitivity policy) writes or edits an extension under `/workspace/ext-drafts/<name>`.
2. Transpile (oxc) and load into a **Tier-2 runtime** with mocked capabilities. Run the extension's own tests (`*.test.ts`, SDK-provided test harness with fake `ctx`).
3. Present to the user as an Inbox item: description, capability manifest (diff vs previous version), source diff, test results, preview of any A2UI templates.
4. On approval: copy to `/extensions/<name>/<version>`, pin its hash, and hot-load in Tier 1.
5. Every version is kept and rollback is one tap. A crash-looping extension (Durable `task_faulted` breaker) is auto-disabled and reported.

### 8.2 Loop for a repo change

1. The agent works on a clone of the PiDroid repository in `/workspace/repo/`. This needs `repo:<remote>` and a GitHub token injected by Rust (git over HTTPS via a Rust git library such as `gix`).
2. It pushes a branch to the PiDroid repository and opens a PR.
3. **The user reviews and merges** (no agent-merged changes). CI builds a signed release on GitHub.
4. Obtainium picks up the release and updates the app. There is no in-app installer.
Heavier repo work can be delegated to a cloud coding agent. PiDroid just tracks the PR as a Durable task that sleeps on a signal. With no server to receive webhooks, that means coarse alarm-driven polling (e.g. hourly, coalesced with other wakes), or a check when the app is opened.

### 8.3 Type-checking

- Transpile-only is the v1 baseline. Safety comes from capabilities, not types.
- For quality, a type-check step is desirable. Running `tsc` in QuickJS is slow, but acceptable for a background job on a few files. Alternatively, type-check in CI when the extension is also committed to a repo.
- Builder to measure `tsc` (or `tsgo` if a JS/WASM build exists) in a Tier-2/3 runtime and decide.

### 8.4 What requires a repo change

- New Rust capabilities or engines;
- new Kotlin device providers;
- new Dart catalog components;
- JS host changes;
- anything in the security boundary.

The SDK and catalog docs the agent reads should state this boundary explicitly, so it proposes the right path.

## 9. Code execution summary

1. **Codemode** (Tier 2): model writes JS calling `await tools.x()`, journaled and replay-safe via `pi-codemode` semantics.
2. **Scratch computation** (Tier 2): a `javascript` tool for data wrangling over files/DB results the agent passes in.
3. **Extension tests** (Tier 2).
4. **Bash (optional, later):** `just-bash` (Vercel, 3.6.x; TS bash interpreter over a virtual FS, no process spawning) in Tier 2 over a VFS view. It needs no WASM, so it can run on QuickJS if its deps allow. Otherwise Tier 3.
5. **Python (optional, later):** Pyodide in Tier 3.

## 10. Testing strategy

- **Rust:** unit tests; property tests for VFS path handling and policy.
- **Pi Durable adapters:** run `registerStorageConformance` and `registerEnvConformance` *inside the real JS host* against the Rust-backed adapters. This runs on Linux CI and on Android.
- **Core integration on Linux:** a `pidroid-core` CLI/test binary drives the full core (JS host + Durable + extensions + llama.cpp with a tiny GGUF + mocked cloud provider) headless. Most behaviour is tested here without an emulator, which is a major improvement over WebView-only testing.
- **Crash/resume tests:** kill the core at random commit points and assert resume (Durable's own guarantee, but our adapters must not break it).
- **Flutter:** widget and golden tests for shell and every catalog component; A2UI conformance fixtures.
- **Android emulator:** service lifecycle, alarms/wakes, JNI providers, downloader, install flow.
- **Physical Pixel 10 Pro (manual or device farm):** NPU path, memory limiter, thermals, tokens/s. Record numbers in `docs/perf/`.
- **Model quality evals:** a small fixed suite (tool-call accuracy, A2UI Express pass@1, sensitivity-routing correctness) run per model and catalog change.

## 11. Phasing

**Phase 0 — spikes** (each a throwaway with a written result):

1. **JS host:** QuickJS-ng + `llrt_modules` on Android arm64 (or our own shims if `llrt_modules` won't build). Verify the Photon/image seam. Load bundled Pi Durable, open SQLite storage via the Rust facade, pass both conformance suites, run a cloud-model turn, kill and resume. Measure boot time and turn overhead. Repeat the minimum on V8-from-source only if QuickJS fails a criterion in §6.2.
2. **LiteRT-LM C API on the Tensor G5 NPU** from Rust with Gemma 4 E2B. Measure prefill/decode tok/s for NPU/GPU/CPU, and session-clone latency.
3. **Memory:** `adb shell am memory-limiter` on a Pixel 10 Pro. Find the real ceiling with E2B and E4B loaded and the core running.
4. **A2UI end-to-end:** `@a2ui/agent` Express in the JS host → `a2ui_flutter` renders. Gemma 4 E2B on device generates a task-list surface. Measure pass@1 and streaming latency for Express vs direct JSON, with and without templates.

**Phase 1 — skeleton:**

- Flutter shell, Rust core, foreground service, cloud model, one conversation, A2UI surfaces, durable resume, broker with fs/net/secret, Inbox approvals.

**Phase 2 — on-device models:**

- engines, catalog, downloads, router, sensitivity labels, prefix reuse, optimization rules.

**Phase 3 — extensions and self-modification:**

- SDK, on-device transpile, Tier-2 sandbox, codemode, authoring loop, skills.

**Phase 4 — repo-change loop and polish:**

- git, PR tracking, release via CI + Obtainium.

Specific assistant abilities come after this, each with its own design.

## 12. Risks

| Risk | Mitigation |
|---|---|
| Pi Durable API churn (experimental) | Exact pins; one wrapper module; conformance suites; upgrade deliberately |
| Pi Durable assumes something QuickJS lacks | Spike 0.1 first; V8 fallback |
| LiteRT-LM C API lacks NPU dispatch | Keep the Kotlin LiteRT host as fallback behind the same trait |
| A2UI packages are pre-1.0 with frequent breaking releases | Pin; renderer conformance fixtures; catalog in our control |
| Small models generate poor UI | Templates/macros; Express; validate-and-repair; route complex UI generation to cloud when sensitivity allows |
| Memory limiter kills the app during inference | Single model; mmap; measured budget; unload on `onTrimMemory`; KV sizing |
| Extension isolation within one JS runtime is weaker than desired | Per-extension runtime if needed; Tier 3 for anything untrusted |
| Multi-device sync later conflicts with "single writer" | Sync at the domain-data layer (extension DBs and files), not harness storage |

## 13. What to port from the current PiDroid

Port as code (re-homed, not re-wired through Tauri):

- `tauri-plugin-file-downloader`: UIDT engine (Kotlin), re-exposed as a plain Android library + JNI surface.
- `tauri-plugin-local-llm`'s llama.cpp engine + chat shim + symbol check script (branch `claude/local-llm-llama-cpp-2f5ksi`), and the `LocalLlmEngine` trait shape.
- LiteRT-LM Kotlin host: only if the C API spike fails. It needs Kotlin 2.4 (K2) and coroutines 1.11 at runtime. Compiling with older Kotlin builds fine, then crashes in `generate()` with `NoSuchMethodError`.
- From `src-tauri/src/`:
  - `fs_bridge.rs` canonicalization;
  - `mount/` registry;
  - `net_fetch.rs` redirect/approval logic;
  - `approval_policy.rs` concepts;
  - `extension_pins.rs`;
  - `jni_util.rs`;
  - `exports.rs` / `share.rs` FileProvider sharing;
  - OAuth token-endpoint allowlist.
- OAuth PKCE/refresh logic from `src/oauth/` (moves to Rust).
- Model catalog structure, SoC variant selection, HF-revision pinning script.

Use as input: the code inventory by role in branch `claude/pidroid-pi-extension-conversion-76p3l3` (`docs/superpowers/audit/2026-07-30-code-inventory-by-role.md`). It marks which current features can become extensions, which helps decide the built-in extension set.

Port as knowledge (documented above): JNI class-loader rule, R8 keep rules, Binder 1 MB limit, NPU manifest entry, 16 KB alignment, `useLegacyPackaging`, Jinja-template artifacts, stop-token scanner, backend probe caching, Qwen think-stripping prefix break, "settle the stream on early failure", fail-closed gates and frozen approved args.

**Old install:** PiDroid Next replaces the current app under the same package id. No data migration: the current app is only used for testing.

Leave behind:

- Node stubs and OPFS;
- worker IPC proxies;
- the hidden-WebView service and its overlay permission;
- base64 IPC envelopes;
- Stronghold;
- the TUI-derived React UI;
- pi-coding-agent integration.

## 14. Decided vs left to the builder

**Decided with the user:**

- Pi Durable as the internal harness.
- UI decoupled via A2UI.
- **Flutter** shell (approach A) with a Rust core and thin Kotlin adapters, accepting four languages.
- Android (Pixel 10 Pro+, latest Android) first; iOS/Linux later.
- Scope: a solid, extensible agent core. Specific abilities (finance, tasks, notes, …) come later.
- Self-extension: on-device TypeScript extensions first; repo changes for low-level work.
- **Privacy labels**, as a guard against mistakes (not a hard boundary) in v1.
- Distribution via Obtainium for now (the user is the main user); a later public release for power users.
- Replaces the current app under the same package id; no migration.
- Don't over-engineer: defer anything not needed for a solid core.

**My calls (open to correction):**

- QuickJS-ng as the leading JS engine candidate.
- oxc for transpilation.
- `specialUse` foreground service; exact alarms for wakes, coalesced.
- Keystore-wrapped secrets replacing Stronghold; typed placeholders for pi-ai.
- Capability-level enforcement in Rust; approvals as typed host errors; fixed non-agent approval UI.
- Per-conversation egress tokens for model requests.
- One context/runtime per extension.
- Extension data in extension DBs.
- Surfaces stored as snapshots.
- Single local-inference queue with foreground preemption.
- The shell layout in §6.7 (gets a visual design pass).
- LiteRT-LM primary / llama.cpp secondary; AICore deferred.
- Human merges every repo change.
- Phasing.

**Left to the builder:**

- Exact crate choices where several fit (git library etc.).
- Router integration point (`beforeProviderRequest` vs provider).
- Codemode default for local models (benchmark).
- Type-check approach (§8.3).
- Visual design details (separate design pass).
