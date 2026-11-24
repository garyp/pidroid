# PiDroid Next — Architecture Design

- **Date:** 2026-11-24 (revised after Elephant-Goldfish review, Stage 7 round 1)
- **Status:** Draft for review
- **Branch:** `claude/fervent-cannon-lvas0s`. The branch starts empty. Selected code from the current PiDroid is copied in during implementation (see [Appendix A](#appendix-a-porting-from-the-current-pidroid)).
- **Owner decisions:** [2026-11-24-pidroid-next-owner-decisions.md](../decisions/2026-11-24-pidroid-next-owner-decisions.md), cited below as "OD-n".
- **Terms used in this document:**
  - *Project owner*: the person who owns the project and made the OD decisions.
  - *User*: whoever uses the app.
  - *Implementer*: whoever builds from this spec.
  - Items marked *(proposed)* are the design author's proposals. They are indexed in [§13](#13-decision-index).

## 1. Problem statement

The current PiDroid has two structural problems:

1. **Its UI is derived from Pi Coding Agent's terminal UI.** It shows a monospace transcript, uses slash commands as its main command surface, and allows model switching only in settings. That is the wrong UI for a phone assistant.
2. **It runs a Node-oriented agent (pi-coding-agent) inside an Android WebView worker.** A large share of the code exists only to work around that choice:
   - Node module stubs;
   - priming of OPFS sync handles, where a miss loses sessions silently;
   - IPC proxies between the worker and the main thread;
   - a hidden WebView in a foreground service, which needs the manual "display over other apps" permission;
   - base64-wrapped binary IPC;
   - pull-based streaming to avoid Tauri Channel misrouting.

   ([code survey](../../../egm-review/context/pidroid-code-survey.md))

Two upstream developments make a cleaner design possible:

- **[Pi Durable](https://github.com/earendil-works/pi)** (`@earendil-works/pi-durable` 1.6.0; [README copy](../../../egm-review/context/pi-durable-README.md)). An embeddable agent harness. It commits every step to pluggable storage before showing it, and resumes after a crash.
- **[A2UI](https://github.com/a2ui-project/a2ui)**. Its protocol reached 1.0 on 2026-11-11; its packages are still 0.x. Agents describe UI as declarative data instead of code. A2UI Express is a compact authoring format aimed at small models ([spec copy](../../../egm-review/context/a2ui-express-spec.md)).

## 2. Intent

PiDroid Next is a personal AI assistant for Android, aimed at power users. Power users here means people comfortable sideloading apps and granting permissions one capability at a time.

**This design covers a well-functioning agent core that is easy to extend with custom abilities.** It does not plan specific abilities. Knowledge management, tasks, finances and phone integrations are examples only (OD-6), used here to sanity-check the extension model.

The app extends itself (OD-7) in two ways:

- **On-device TypeScript extensions**, written by the agent and live without a rebuild, wherever possible.
- **Repository changes** for low-level work: new native capability, or Rust/Kotlin/Dart changes. These are handed to a cloud coding agent and shipped as a new release.

## 3. Glossary

**Pi Durable terms** (see the [README copy](../../../egm-review/context/pi-durable-README.md)):

| Term | Meaning |
|---|---|
| Harness | One open storage plus the machinery that runs agents on it. Every change is an atomic commit, and nothing is shown before it is stored. |
| Conversation | An append-only transcript of entries (user, assistant, tool result, …). |
| Document | Typed JSON state stored by the harness (e.g. `pi.agent`, or your own kinds). |
| Task | A durable state machine that checkpoints every phase. Model generations and tool calls are tasks. |
| Submission | Input given to the harness. Idempotent by `requestId`. |
| Signal / sleep | A task can sleep until a time or until an external signal arrives (e.g. a human approval), and survives restarts while waiting. |
| Hook | Extension callbacks around generations and tools. `beforeTool` can block, rewrite or park a tool call. `beforeProviderRequest` can replace the provider request body. |
| `onWake` | Host callback reporting the earliest time the harness needs to run (`at`) and whether work is `active`. Used by hosts that can be evicted. |
| `onReport` | Host callback for failures (`storage_failed`, `task_faulted`, `task_interrupted`, …). |
| Registry / extension | `defineExtension({tools, sections, hooks, wraps, tasks})` installs into a registry that can be changed at runtime. Conversations store extension names only. |
| Deferred tool / `tool_search` | Tools hidden from the model until it searches for them, which keeps prompts small. |
| Compaction | Summarizing older entries. Configurable per model (`compaction.modelOverrides`). |
| Codemode replay | `pi-codemode` runs model-written JS with a virtual clock, seeded randomness, and journaled tool results. After a restart, a script replays without redoing finished tool calls. |

**A2UI terms:**

| Term | Meaning |
|---|---|
| Surface | A rendered UI region the agent creates and updates (inline in a conversation, or pinned to Home). |
| Catalog | The JSON-Schema list of components and functions an agent may use. The *Basic Catalog* ships with every renderer; a custom catalog adds app-specific components. |
| Data model | JSON data bound into a surface. Updated without re-sending structure. |
| Action / `functionCall` | A user interaction either sends an `action` to the agent (a new turn), or calls a catalog function. |
| Renderer function | A catalog function executed by the renderer (e.g. `openUrl`). |
| Express | Compact line-based authoring syntax that the agent SDK compiles to wire JSON. |

**Local terms:**

| Term | Meaning |
|---|---|
| Core | The Rust process component that owns storage, policy, network, secrets, models and the agent runtime. |
| Agent runtime | The embedded JS engine running Pi Durable, pi-ai, the A2UI agent SDK and all extensions. Untrusted (§7.3). |
| Capability | A named permission for one kind of side effect (e.g. `net:https://api.example.com`). |
| Grant | Rust-stored permission for a capability, in one of three modes: `allow` (always or per conversation), `ask` (each use approved), or `deny`. |
| UIDT | Android "user-initiated data transfer" job, used by the existing downloader. |

## 4. Goals, non-goals, anti-goals, targets

### Goals

1. **Assistant UX.** The primary UI is agent-generated, persistent A2UI surfaces (lists, forms, summaries, dashboards), rendered natively. Conversation is the way in, not the whole app.
2. **Cloud models in v1. On-device models as a fast follow,** with all plumbing for them present in v1 (OD-11).
3. **Strong security.** Every side effect is a capability checked in Rust. Secrets never enter the agent runtime. Agent-written code runs sandboxed.
4. **Skills** (agentskills.io `SKILL.md`) and **TypeScript extensions**, authored on the device by the agent and transpiled there.
5. **Agent-driven code execution:** codemode (scripts that call tools), scratch computation, and extension tests.
6. **Durability.** Agent work survives process death, restarts and days-long waits. On power loss the newest commit may be lost (SQLite WAL, `synchronous=NORMAL`).
7. **Portability later.** The core runs unchanged on Linux desktop, which is also the main test host, and later on iOS. Only the platform adapters are rewritten.
8. **Strict layer separation (OD-19).** Each layer sits behind a named interface (§6.3), so implementations can be swapped for experiments, and components reused across platforms with platform-specific replacements plugged in.

### Non-goals

- iOS and Linux desktop *apps* in this design's phases.
- Devices other than Pixel 10 Pro and newer on the latest Android (OD-5).
- Planning specific abilities (OD-6).
- Compatibility with pi-coding-agent extensions or session files.
- Privacy labels, multi-device sync, or a real Linux/bash environment (see [§12 Later](#12-later)).

### Anti-goals

- **A chat transcript as the main screen,** or any terminal-like UI.
- **Security that depends on JavaScript behaving.** JS-side checks are UX or bug-catching, never the boundary.
- **Built-in features that use private host hooks.** Built-ins use the same public SDK as other extensions. A gap a built-in hits is a gap in the SDK.
- **Background work that dies silently,** or needs manually granted special permissions (e.g. overlay).
- **Over-engineering (OD-8).** Anything not needed by Phases 0–2 (the *core*) waits for its phase.

### Targets

These are guidelines, revisable during implementation (OD-18).

- Home appears within 1 s of cold start on a Pixel 10 Pro, from stored surfaces.
- After the process is killed mid-task with the screen off, work resumes within about 90 s.
- Every side effect passes a Rust grant check, verified by tests.
- An agent-written extension goes from draft to enabled without an app rebuild.

## 5. Constraints and facts

| Fact | Consequence |
|---|---|
| Pi Durable is "Experimental. The API changes without notice between releases." | Pin exact versions and keep all Durable calls in one TS module (`core/harness`). Run Durable's conformance suites on upgrade, and consider vendoring the package. |
| Pi Durable has portable SQLite/JSONL storage cores that need only an async `SqliteDatabase` facade (`exec/run/get/all/transaction/close`). It ships `registerStorageConformance` / `registerEnvConformance` test suites. Node built-ins appear only in its `*/node` subpaths ([harness survey](../../../egm-review/context/research-agent-harnesses.md)). | Storage is Rust SQLite behind that facade, with no IndexedDB or OPFS. The core of the package can run without Node. |
| Durable tools touch files and processes only through a host-supplied `ExecutionEnv`. Its `read` tool works without an image processor (common image formats pass through). | Rust owns the filesystem. Photon (a WASM image library) is not needed in v1. |
| `pi-codemode`'s portable `InlineCodemodeSandbox` runs QuickJS compiled to WebAssembly. | The agent runtime needs a `WebAssembly` API (§7.8). |
| The Rust `v8` crate publishes no Android prebuilds. Six releases from v130 to v152.2.0 were checked, and Android is not in its CI. Third-party V8 builds cannot be linked with its bindings ([V8 research](../../../egm-review/context/research-v8-on-android.md)). | V8 is possible only via our own CI source build. QuickJS is the starting engine (OD-20). |
| A2UI: protocol 1.0, packages 0.x. `a2ui_flutter` 0.5.0 supports 1.0 and, with `a2ui_core`, replaces `genui`. The TS agent SDK `@a2ui/agent` 0.2.1 compiles Express to wire JSON, streaming. | Flutter UI uses `a2ui_core` + `a2ui_flutter`. The agent SDK runs in the agent runtime. Pin exact versions. |
| Express in the project's benchmark (gemini-3.8-flash, 54 samples): 63% fewer output tokens with thinking disabled (23% with unbounded thinking), same first-try pass rate. One unverified third-party write-up measured Express *slower* end to end. No data exists for Gemma-class on-device models ([inference formats](../../../egm-review/context/a2ui-inference-formats.mdx)). | Express is the SDK default for cloud models in v1. Spike 0.4 measures it on device. |
| AICore / Gemini Nano refuses inference unless the app is the top foreground app, including from a foreground service. | Not usable for background agent work. Out of scope. |
| LiteRT-LM runs on the Tensor G5 NPU of a Pixel 10 Pro (verified on branch `claude/gemma4-npu-runtime-bundle-pmgxoq`). Converted model artifacts with stripped templates return tool calls as plain text and ignore thinking control ([branch survey](../../../egm-review/context/pidroid-branch-survey.md)). | One on-device candidate. Tool-call reliability must be tested (spike 0.2). |
| llama.cpp via the `llama-cpp-2` Rust crate works on Android (CPU), from PiDroid's own branch and from Ente's Ensu. Ensu uses hand-written tool formats per model family, with GBNF-constrained decoding ([Ensu research](../../../egm-review/context/research-llamacpp-rationale-and-ensu.md)). | The other on-device candidate (OD-12). |
| Android 17 memory limiter: going over the limit pushes the app to zRAM and can kill it. The limit cannot be queried, and whether it counts per app or per process is unknown. | Measured in spike 0.3 before on-device models ship. |
| Third-party apps cannot create AVF virtual machines. Android forbids executing files that the app itself wrote (W^X). | No Linux sandbox. Isolation is in-process (WebAssembly) or via `isolatedProcess` services. All native code ships in the APK. |
| Distribution is through Obtainium (GitHub releases) for now (OD-9). | No in-app installer. Keep permissions justifiable for a later public release. |

## 6. Architecture

### 6.1 Overview

```text
+----------------------------- Android app process (app.pidroid) ------------------------------+
|                                                                                              |
|  Flutter UI (Dart)                            Kotlin platform adapters                       |
|  +-------------------------------+            +-------------------------------------------+  |
|  | Shell: Home, Inbox,           |            | Foreground service, wakelock, alarms      |  |
|  |  Conversations, Settings      |            | Keystore (secret wrapping key)            |  |
|  | Composer (on every screen)    |            | Device providers (intents, share, SAF,    |  |
|  | a2ui_flutter + PiDroid catalog|            |  notifications)                           |  |
|  | Trusted approval card (fixed) |            | Downloader (UIDT, :downloader process)    |  |
|  +---------------+---------------+            +--------------------^----------------------+  |
|                  | UI gateway (flutter_rust_bridge)                | platform adapter (JNI)  |
|                  v                                                 |                         |
|  +------------------------------- Rust core (trusted) -------------+-----------------------+ |
|  | Capability broker: grants, approvals, audit    Secrets (Keystore-wrapped, origin-bound) | |
|  | Storage: SQLite (harness, surfaces, policy, extension data)   VFS (mounts)              | |
|  | Net egress: origin policy, SSRF filter, secret injection      Model gateway + queue     | |
|  | TS toolchain (oxc transpile, module loader)     [on-device phase] Model engines         | |
|  |  +----------------- message-only interface ("agent runtime boundary") ---------------+  | |
|  |  | Agent runtime (UNTRUSTED): QuickJS + Web API shims + WebAssembly interpreter      |  | |
|  |  |   Pi Durable harness, pi-ai, @a2ui/agent, @pidroid/sdk, all extensions            |  | |
|  |  |   Codemode / scratch code: pi-codemode InlineCodemodeSandbox (QuickJS-in-Wasm)    |  | |
|  |  +-----------------------------------------------------------------------------------+  | |
|  +-----------------------------------------------------------------------------------------+ |
+----------------------------------------------------------------------------------------------+
```

### 6.2 Key properties

1. **The agent runs in core-owned threads, not a WebView.** The foreground service only keeps the process alive. The agent keeps working when the Flutter engine is detached.
2. **The UI is a viewer.** It holds no agent state. On attach it reads stored surfaces and harness observations from the core.
3. **Rust is the only hard security boundary (OD-13).** The agent runtime, meaning Pi Durable plus all extensions, is treated as untrusted. It affects the world only through the message-only interface, and every message is checked by the broker (§7.3).
4. **The core is platform-neutral.** Everything except the Kotlin adapters and the Flutter shell builds and runs on Linux, which hosts most tests and a CLI.

### 6.3 Layers and interfaces (OD-19)

Each layer has one interface, and the components on either side can be swapped independently.

| Interface | Between | Form | Swappable implementations |
|---|---|---|---|
| `AgentRuntime` | Rust core ↔ JS engine | Rust trait plus a serialized message protocol (no shared objects) | QuickJS in-process (v1); V8; out-of-process runtime (Phase 4) |
| `core/harness` | SDK/extensions ↔ Pi Durable | One TS module wrapping all Durable calls | Pi Durable versions; another harness |
| Storage facade | Pi Durable ↔ SQLite | Durable's async `SqliteDatabase` facade | Rust SQLite; in-memory for tests |
| `ExecutionEnv` | Durable tools ↔ files | Durable's env interface over the Rust VFS | VFS; test env |
| Capability API | Agent runtime ↔ broker | One JSON-Schema capability schema. Rust types and TS `.d.ts` are generated with existing JSON-Schema generators. | — |
| `ModelGateway` | pi-ai ↔ providers | A pi-ai provider wrapper (TS) plus a Rust queue and egress | Cloud providers; local engines |
| `ModelEngine` | Gateway ↔ on-device runtime | Rust trait: `load`, `generate` (streaming, tools, optional constraint), `cancel`, `unload`, `status` | LiteRT-LM; llama.cpp; test engine |
| UI gateway | Core ↔ UI shell | `flutter_rust_bridge` typed streams: A2UI messages per surface, harness observations, approvals | Flutter; later SwiftUI or desktop shells |
| Renderer | A2UI ↔ widgets | A2UI 1.0 plus our catalog | `a2ui_flutter`; other A2UI renderers |
| Platform adapter | Core ↔ OS | `device_call(provider, op, json)` plus a fixed lifecycle list (service, wakelock, alarms, keystore) | Kotlin (Android); Swift (iOS later); desktop stubs |

## 7. Components

### 7.1 Process and lifecycle

- **Processes.** One app process for UI, core and agent runtime. The existing downloader keeps its own `:downloader` process, because a Task-Manager "Stop" kills the job's process. Phase 4 moves the agent runtime into an `isolatedProcess` service (§7.3).
- **Foreground service.**
  - Type `specialUse` *(proposed)*, because `dataSync` has a daily time cap since Android 15.
  - Started when the harness reports active work, stopped when it does not.
  - No overlay and no hidden WebView.
- **Two-path waker, driven by `harness.wake()`:**
  - **While the process is alive and work is active:** hold a partial wakelock (capped, audited) and run short sleeps on an in-process Rust timer.
  - **Always:** keep one exact alarm armed as a backstop (`setExactAndAllowWhileIdle`; `setAlarmClock` for user-visible reminders). While work is active it is Durable's roughly 60 s recovery heartbeat; while idle, the earliest deadline.
  - Exact alarms are exempt from Android's background foreground-service-start restriction; WorkManager jobs are not. WorkManager is used only for maintenance that never needs the foreground service.
  - Use `USE_EXACT_ALARM` (no user grant needed for sideloaded builds). Revisit with `SCHEDULE_EXACT_ALARM` if the app ever ships on Play.
  - Both wake paths can call `resume()`, so a double start of the foreground service is guarded.
- **Process death mid-turn** is handled by Durable: an interrupted model request counts as a failed attempt and is retried, and tool calls are journaled.
- **Boot.** A `BOOT_COMPLETED` receiver only re-arms the next alarm.
- **Storage ownership.** One process owns each SQLite database. The UI never opens them directly.

### 7.2 Agent runtime (JS host)

- **Engine (OD-20):** QuickJS-ng via `rquickjs`, behind the `AgentRuntime` trait. V8 is the fallback, built from source for Android in our own CI and consumed via `RUSTY_V8_ARCHIVE`.
- **Web APIs provided by Rust:**
  - `fetch` and streams, `TextEncoder`/`TextDecoder`, `URL`, `AbortController`, timers;
  - `crypto.getRandomValues` / `randomUUID` / `subtle.digest`, `structuredClone`, `queueMicrotask`;
  - a `WebAssembly` API (§7.8).

  `llrt_modules` may supply some of these. Its own networking must be excluded: `fetch` is always backed by the broker (§7.3). Our own Rust shims are the fallback.
- **No Node built-ins.** Pi packages are pre-bundled at build time, and any Node imports are aliased to small shims there.
- **On-device TypeScript:** `oxc_transformer` strips types *(proposed; no benchmark run; swc is an acceptable substitute)*. A Rust module loader resolves relative imports and an import map (`@pidroid/sdk`, `@a2ui/agent`, vendored pure-ESM packages). Results are cached by content hash. Type-checking is not part of the safety story.
- **Startup:** the bundled core (Pi + SDK) is precompiled to engine bytecode at build time.

QuickJS vs V8, summarized from the [V8 research](../../../egm-review/context/research-v8-on-android.md):

| | QuickJS-ng | V8 (own CI build) |
|---|---|---|
| Execution | Interpreter, no JIT | JIT |
| Baseline memory per runtime | Under 1 MB | Several MB; tens of MB in practice |
| Android build | `cc` only, about 1 MB | GN/ninja source build, hours per version bump, about 20–30 MB per ABI, occasional Android patches |
| `Intl` | Little or none | Full |
| WebAssembly | Via a Rust interpreter (§7.8) | Native |
| DevTools debugging | None | Chrome DevTools inspector |
| iOS | Unchanged | Jitless only |

### 7.3 Security boundary and capability broker

**Boundary model (OD-13).** The trusted computing base is the Rust core, the Kotlin adapters, and the fixed parts of the Flutter UI (shell chrome and the approval card).

Everything in the agent runtime is untrusted: Pi Durable, pi-ai, the A2UI agent SDK, built-in extensions and agent-written extensions. The reasoning is that a prompt-injected agent can already do anything its tools allow, so a malicious extension is no worse than a hijacked agent. Protecting the user from the agent's capabilities is what matters, and Rust does that.

**What Rust guarantees without trusting JS:**

- secrets never enter the runtime (below);
- every side effect is a capability checked against Rust-stored grants;
- `ask` grants require an approval the user gives in a UI the agent cannot draw, imitate or answer;
- grants, the audit log, extension pins and secrets live in Rust-owned storage that the runtime cannot write;
- user data is exportable (§7.4).

**What is given up (recorded in [§9](#9-risks-and-mitigations)):**

- **No per-extension enforcement.** Grants apply to the whole runtime. Extension manifests declare *intent* (shown when enabling); they are not enforced per extension.
- **The runtime can rewrite its own history and state.** That is recoverable via export and visible via the audit log, but not prevented.
- **Memory-safety bugs in the C engine** would expose the core while the runtime is in-process. Mitigated by the Phase 4 process split.

**Process split (Phase 4).** The `AgentRuntime` interface is message-only from v1. Phase 4 moves the runtime into an `isolatedProcess` service (separate UID, no permissions) before the first public release.

**Future layer (OD-14).** Extensions load through an `@pidroid/sdk` wrapper that gives each extension its own capability view and tags each host call with the extension name. This lets an *advisory* per-extension permission layer catch buggy extensions later ([§12](#12-later)). In v1 the tag is used for audit only.

**Capabilities:**

- `fs:<mount>:{read,write}`
- `net:<origin>`
- `secret:<name>:inject`
- `db:<namespace>`
- `surface:write`
- `device:<provider>.<op>`, e.g. `device:intents.open`, `device:share`, `device:notify.post`
- `model:<provider>`

**Core-only capabilities.** These are never grantable to the runtime and change only through the trusted UI:

- install or enable extensions;
- create extension pins;
- change grants or secrets.

**Approvals (single mechanism):**

1. Each tool declares the capabilities it needs (static, or computed from arguments).
2. A core `beforeTool` hook asks Rust whether they are covered **before `execute()` runs**.
3. If an `ask` approval is needed, the tool call parks on a Durable signal.
4. Only Rust delivers that signal, from the trusted approval channel. The answer mints a grant bound to the exact request.
5. Rust re-checks the grant when the call wakes. Because the park happens before any side effect, Durable's re-run of `execute()` on wake repeats nothing.
6. A capability missing *inside* `execute()` (an under-declared tool) is a plain error, never a park.

Under the boundary model, the `beforeTool` step is flow control. Enforcement is the Rust check on every host call.

**Approval UI.**

- Approval cards are rendered by a fixed Dart component from Rust-owned data: capability, scope, and a description generated from the capability schema.
- The agent may add an explanation, shown marked "the agent says".
- Approval answers use a dedicated UI→core channel bound to a pending-approval id. They never go through A2UI actions or `functionCall`s.

**UI→core messages** are of four kinds:

- A2UI `action` events;
- A2UI `functionCall`s;
- composer submissions;
- approval answers (trusted channel only).

The agent's A2UI catalogs exclude renderer functions that act outside the app. Opening links and sharing go through `device:intents.open` and `device:share`.

**Secrets:**

- Stored in SQLite, encrypted with an AES key held in Android Keystore (StrongBox where available).
- Each secret is stored with the list of origins it may be sent to, pre-filled for known providers.
- The runtime sees only typed placeholders (e.g. `pidroid-secret:anthropic:oauth`). Rust substitutes a placeholder only on requests to that secret's origins. A placeholder seen in any other request is refused and audited.
- v1 supports only the cloud providers actually used. Each has a small Rust auth-header adapter tested against recorded requests.
- OAuth token refresh happens in Rust.

**Network egress.** All egress goes through Rust:

- per-origin grants;
- manual redirect handling, with a re-check and cross-origin credential stripping on every hop;
- SSRF filtering on the **resolved IP at connect time**, for every hop. Private, loopback and link-local ranges are blocked unless explicitly granted.

**Audit.** Every grant, denial, approval, egress, wakelock acquisition and placeholder refusal goes to an append-only audit table (Settings → Activity).

### 7.4 Storage and data

- **Databases:**
  - `harness.db`: Pi Durable, via its portable SQLite core over the Rust facade; WAL, `synchronous=NORMAL`.
  - `surfaces.db`: surface structure and data (below). Rust-readable for fast Home rendering.
  - `ext/<namespace>.db`: extension data via `db:<namespace>`.
  - `policy.db`: grants, approvals, audit, secrets, pins. Never writable by the runtime.
- **Surfaces.**
  - Each surface is stored as **structure** (A2UI components) plus **data** (A2UI data model), written by the runtime through `surface:write`.
  - Home renders straight from `surfaces.db` before the agent runtime starts.
  - Extensions refresh data with A2UI data-model updates, with no model involved. Structural regeneration goes through the model queue.
  - A surface shows its "as of" time once older than its declared freshness.
- **VFS mounts** (Rust; canonicalization ported from the current `fs_bridge.rs`):
  - `/files`: user documents, exportable;
  - `/inbox`: share-target drops;
  - `/workspace`: agent scratch;
  - `/extensions`: extension sources, writable only through the install flow;
  - `/shared`: user-picked SAF folder trees, per grant.

  Durable's `ExecutionEnv` is implemented on the VFS, and `exec` is unsupported in v1.
- **Export and backup (v1).** A manual zip of all databases plus `/files`, saved to a user-chosen location.
- **`storage_failed`.** The core shows an Inbox error and reopens storage. Durable commits are atomic, so reopening is consistent.

### 7.5 Models

**Model gateway.**

- Every model request, including compaction and SDK `ctx.model` calls, goes through one core-owned pi-ai provider wrapper and a Rust queue.
- The queue orders foreground work (the user is looking at it) before background work. There is no preemption, and no thermal or memory routing.
- The gateway tags each request with its conversation. This is where on-device routing, and later privacy labels, attach.
- How the tag travels (pi-ai per-request `fetch`/headers, or the Rust provider adapters) is settled in spike 0.1.

**v1: cloud providers** via pi-ai. All requests go through Rust egress with secret injection, and only the providers actually used are supported.

**On-device (Phase 3, OD-11/12).**

- Engines implement `ModelEngine`, ported from the llama.cpp branch's `LocalLlmEngine` trait. One generative model is loaded at a time.
- **Engine bake-off (spike 0.2).** LiteRT-LM (NPU/GPU; C API from Rust, falling back to the existing Kotlin host over JNI) against llama.cpp (CPU; ported from branch `claude/local-llm-llama-cpp-2f5ksi`, with Ensu-style grammars per model family). Ship whatever passes; both if both pass.
- **Crash handling.**
  - Inference runs in-process at first (accepted risk).
  - Rust records the engine, model and context size active when a local generation was interrupted. Retries step down: smaller context, then a smaller model, otherwise wait.
  - A separate inference process is reconsidered if spike 0.3 shows the memory limit counts per process, or if crash rates warrant it.
- **Prefix reuse.** One mechanism, chosen from spike data. LiteRT session clone is *expected* to take under 10 ms (to be measured).
- **Optimization rules:**
  - Keep a stable prompt prefix (system prompt, then tools in a deterministic order, then conversation), with volatile data placed in the latest turn.
  - Use only artifacts that preserve the Jinja template.
  - Use Durable deferred tools plus `tool_search`, so a local model sees about 5–10 tools.
  - Per-model compaction via Durable's `compaction.modelOverrides`.
  - Use constrained decoding for tool calls where the engine supports it safely.
  - Canonicalize history so replayed turns render identically (e.g. Qwen3.5 drops `<think>` on replay).
- **Model catalog.** Ships inside the app and is updated with releases. Each entry carries: runtime, hardware variant, Hugging Face revision pin, SHA-256, size, context window and capabilities. Downloads use the UIDT downloader.
- **Initial candidates:**
  - Gemma 4 E2B as the default;
  - Gemma 4 E4B if spike 0.3 allows;
  - Qwen3.5 2B/4B as alternates (a deliberate change from the branch's 0.8B/9B picks; matches Ensu's mid-size choices).

### 7.6 UI (Flutter)

**Shell** *(proposed; visual design gets its own pass with mockups)*:

- **Home:** pinned surfaces.
- **Inbox:** approvals, agent questions, finished background work, failures. Notifications deep-link here.
- **Conversations:** search, with turns shown as compact cards. A2UI surfaces appear inline, and tool activity collapses into one "what I did" row per turn.
- **Composer:** on every screen. Text, voice, attachments, share-in, and a visible model picker.
- **Settings:** models, extensions (enable, capabilities, versions, rollback), grants and activity, accounts, export.

**Rendering:**

- `a2ui_core` + `a2ui_flutter` (not `genui`), with the Basic Catalog plus a small PiDroid catalog (e.g. Markdown, FileCard) that grows as abilities need it.
- Extensions cannot ship Dart. New components are repository changes.
- Surfaces use A2UI's own `_template` and macros; there is no PiDroid template format.

**Agent side:**

- `@a2ui/agent` runs in the agent runtime. Express is the SDK default for cloud models.
- The SDK's validate-and-repair loop returns errors to the model.
- The SDK's Node `fs`/`path` imports are replaced at bundle time.

### 7.7 Extensions and skills

**Extension package.** A directory containing:

- `pidroid.extension.json`: name, version, description, entry, *declared* capabilities (intent; §7.3), settings schema;
- multi-file TypeScript (ES modules) importing only `@pidroid/sdk`, `@a2ui/agent`, vendored packages and its own files.

**SDK.** `@pidroid/sdk` wraps Durable's `defineExtension`. It adds:

- typed capability access (`ctx.fs`, `ctx.db`, `ctx.net`, `ctx.device.*`, `ctx.surface`, `ctx.model`);
- scheduled tasks and settings;
- the per-extension capability view and call tagging (§7.3).

Built-ins use only the SDK. The v1 built-ins are file tools, device intents and share, the skills loader, and model policy.

**Skills.** agentskills.io `SKILL.md` directories under `/files/skills`. A built-in indexes names and descriptions into a prompt section and loads bodies on demand. Skill files grant nothing.

**Hot reload.** Durable's registry can be changed at runtime. Running calls finish on the old code. Conversations store extension names, and Durable reports `task_outdated` if a task kind disappears.

### 7.8 Code execution

- **WebAssembly in the runtime.** The agent runtime gets a `WebAssembly` API backed by a pure-Rust interpreter (wasmi, or Wasmtime's Pulley interpreter). Neither uses a JIT, so W^X does not apply.
- **What uses it.** Codemode, scratch computation, and test runs of unapproved extensions use `pi-codemode`'s upstream `InlineCodemodeSandbox` unchanged. Replay semantics come from upstream.
- **Defense in depth.** Model-written code is also memory-isolated by WebAssembly.
- **Trade-off.** A script interpreted twice over is slow. That is acceptable for tool-orchestrating codemode, not for heavy computation ([§12](#12-later)).
- **Default use.** Codemode is the default way to chain tools on cloud models. Its default for local models is decided by Phase 3 benchmarks.

### 7.9 Device capabilities

Each Kotlin adapter is a provider behind `device_call`, with its schema in the capability schema.

v1 providers:

- notifications with actions (approvals, Inbox);
- share-in (intent filter → `/inbox`);
- intents-out and share-out (FileProvider `content://`; never Intent extras over 1 MB);
- SAF folder grants.

Later providers (calendar, contacts, location, …) are repository changes, added as abilities need them.

### 7.10 Self-modification

**On-device extension loop (Phase 2):**

1. The agent drafts an extension under `/workspace/ext-drafts/<name>`.
2. It is transpiled and run in a codemode-style WebAssembly sandbox with mocked capabilities, and its `*.test.ts` files run there.
3. The user sees an Inbox item, rendered by trusted UI, containing: description, declared capabilities (with a diff from the previous version), source diff, test results, and surface previews.
4. On approval, Rust copies the extension to `/extensions/<name>/<version>`, pins its hash and hot-loads it.
5. Every version is kept, and rollback is one tap. A crash-looping extension (Durable `task_faulted` breaker) is disabled and reported.

**Repository changes (Phase 2):**

- No git on the device.
- For low-level work, the agent writes a short change spec and hands it to a cloud coding agent (e.g. as an issue or task that the agent picks up). The project owner reviews and merges the PR.
- **CI rules:**
  - release signing runs only in tag or protected-branch workflows;
  - PR builds get no secrets;
  - tokens are fine-grained, without workflow scope;
  - PRs that change workflows or CI config are flagged.
- Obtainium's release check delivers updates.

What requires a repository change: new Rust capabilities or engines, new Kotlin providers, new Dart catalog components, agent-runtime changes, and anything in the trusted computing base. The SDK docs state this, so the agent proposes the right path.

### 7.11 Observability

- `pi-telemetry` spans and Durable `onReport` go to a local ring-buffer table.
- Settings → Diagnostics shows the task graph, recent spans, model status, memory and the audit log.
- Nothing leaves the device.

## 8. Alternatives considered

Harness and UI-protocol rows are based on dedicated surveys ([harnesses](../../../egm-review/context/research-agent-harnesses.md), [UI protocols](../../../egm-review/context/research-agent-ui-protocols.md)).

| Decision | Options | Trade-offs | Chosen and why |
|---|---|---|---|
| Agent harness (OD-2) | **Pi Durable**; pi-agent-core / pi-coding-agent; Koog (Kotlin); Rig (Rust) + own durability; Vercel AI SDK + Workflow; LangGraph.js; server-based (Temporal/Restate/DBOS, Cloudflare Agents, Mastra) | Koog is native on Android with LiteRT, but moves the host to Kotlin and lacks codemode, durable sleeps and TS extensions. Rig means rebuilding durability, approvals, compaction and `tool_search`. Workflow needs Node and a server-side backend. LangGraph re-runs nodes on resume. The server-based options need a server. pi-agent-core has no durability. | Pi Durable is the only candidate with commit-before-show durability, signals, approval parking, deferred tools, codemode replay and pluggable storage, with no Node in its core. Risk: experimental API (§9). |
| Agent→UI (OD-3) | **A2UI**; MCP Apps; OpenUI Lang; json-render; Adaptive Cards; Vercel genUI / Tambo / Thesys; AG-UI | MCP Apps renders HTML/JS, which fails "UI is data". OpenUI and json-render have no Flutter renderer. Adaptive Cards suits static cards, with community-only Flutter support. The React frameworks need a server. AG-UI is a transport that carries A2UI. | A2UI: declarative catalog data, transport-agnostic, first-party Flutter renderer, Express for small models, stable 1.0 spec. |
| Where the agent runs | **Embedded engine in the core**; Jetpack JavaScriptEngine; hidden WebView (current app) | JavaScriptEngine offers no host-function binding, so every host call is IPC; it has no fetch, filesystem or modules. A hidden WebView needs the overlay permission plus IPC proxies, and has the problems in §1. | Embedded engine: direct host calls, no WebView. |
| JS engine (OD-20) | **QuickJS-ng**; V8 via own CI build; prebuilt V8 (Javet, Kudo, NativeScript) | See the table in §7.2. Prebuilt V8 builds cannot be linked with the Rust `v8` bindings; Javet works only through a Java/JNI API. | QuickJS first, for build simplicity, memory and iOS. V8 if spike 0.1 fails, or by choice for DevTools. |
| Security boundary (OD-13) | **Rust only; all JS untrusted**; per-extension sandboxes with an SDK bridge | Per-extension sandboxes conflict with Durable's in-process extension model (live `api`/`tx` objects) and need a large proxy layer. | Rust-only boundary, plus a later advisory layer (OD-14). |
| Process layout | **Single process now, runtime split in Phase 4**; split from day one; separate inference process | A split costs IPC and lifecycle code. The single process exposes the core to engine memory bugs and puts inference crashes in the same crash domain. | Message-only interface from v1; split before public release; inference split only if data warrants (§7.5). |
| UI shell (OD-4) | **A. Flutter**; B. Tauri 2 + web UI; C. Jetpack Compose | B: WebView-rendered UI and React A2UI renderer; reuses Tauri plugins; one fewer language; Tauri's main benefit (hosting the WebView agent) is gone. C: platform widgets, but the official A2UI Compose renderer supports protocol 0.9.1 only; iOS needs Compose Multiplatform plus a community renderer; Linux runs on the JVM. | Flutter: official A2UI 1.0 renderer, Material 3 widgets, the same code on iOS and Linux. |
| On-device engine (OD-12) | **LiteRT-LM and/or llama.cpp, by bake-off**; ExecuTorch; MLC; AICore | LiteRT-LM is the only NPU path on Tensor, but tool-call reliability depends on the artifact. llama.cpp has broad GGUF availability and proven tool calling with grammars (Ensu), CPU only on Android. ExecuTorch has no Tensor backend. AICore is foreground-only. | Bake-off (spike 0.2). |
| Smaller calls | Transpiler: oxc vs swc. Foreground-service type: `specialUse` vs `dataSync`. Secrets: Keystore-wrapped SQLite vs Stronghold. Surfaces: Rust table vs Durable documents. | Stronghold deadlocked under concurrency and took about 30 s per save in the current app. `dataSync` has a daily time cap. Durable documents need the runtime booted before Home can render. | oxc; `specialUse`; Keystore-wrapped SQLite; Rust table. All *(proposed)*. |

## 9. Risks and mitigations

| Risk | Kind | Mitigation |
|---|---|---|
| Pi Durable API churn (experimental) | Dependency | Exact pins; one `core/harness` module; Durable's conformance suites; vendoring as an option |
| Pi Durable or its deps need something QuickJS lacks (e.g. `Intl`) | Dependency | Spike 0.1 checks; V8 fallback |
| `llrt_modules` (beta) won't build on Android | Build | Own Rust shims |
| V8 fallback build cost and Android breakage | Build | Pinned version; one CI job; publish the artifact |
| A2UI packages are 0.x | Dependency | Exact pins; renderer fixture tests; catalog under our control |
| Express parsing is slow on QuickJS | Performance | Spike 0.1 measures per-turn overhead |
| A memory-safety bug in the engine exposes the core before the Phase 4 split | Security | Accepted while the owner is the only user; split required before public release |
| No per-extension enforcement; buggy extensions can damage data | Security | Approvals for `ask` capabilities; audit; export/backup; advisory layer later (OD-14) |
| The runtime can rewrite its own state | Security | Rust-owned policy storage; audit; export |
| pi-ai auth-header formats change | Dependency / security | Rust adapters per provider; recorded-request tests; pins |
| Prompt injection exfiltrates data via granted origins | Security | Per-origin grants, `ask` mode, origin-bound secrets, SSRF filter, audit; privacy labels later |
| Approval fatigue | UX / security | Scoped grants (per conversation, always); good defaults |
| A malicious CI change leaks the signing key | Supply chain | §7.10 CI rules |
| Inference crash or memory kill takes down the core | Reliability | Durable resume; step-down retry; spike 0.3; optional inference process |
| On-device models fail the bars | Product | Ship only what passes; cloud remains |
| Play policy (`specialUse`, exact alarms, notification listener) | Distribution | Sideload/Obtainium now; review in Phase 4 |
| Scalability: single device, one writer per database, the memory ceiling for models | Scalability | Export/backup; sync is "Later"; spike 0.3 |

## 10. Testing strategy

- **Rust:** unit tests, plus property tests for VFS paths, grants and egress policy.
- **Pi Durable adapters:** `registerStorageConformance` and `registerEnvConformance` run inside the real agent runtime against the Rust adapters, on Linux CI and on Android.
- **Core on Linux:** a `pidroid-core` CLI drives the full core (runtime + Durable + extensions + a mocked cloud provider) headless. It needs no emulator or WebView.
- **Crash and resume:** kill the core at random commit points and assert it resumes.
- **Flutter:** widget and golden tests for the shell and the catalog; A2UI conformance fixtures.
- **Android emulator:**
  - service lifecycle;
  - the waker (kill mid-turn with the app closed, then resume on the heartbeat);
  - JNI providers;
  - downloader.
- **Adversarial suite** (Phase 4; small parts earlier):
  - a hostile extension or script reading secrets;
  - placeholder use toward the wrong origins;
  - capability calls without grants;
  - forging approvals via A2UI;
  - SSRF and DNS rebinding;
  - a prompt-injection set against the approval flow.
- **Physical Pixel 10 Pro:** on-device phase measurements, recorded in `docs/perf/`.

## 11. Phasing

**Phase 0: spike 0.1, the JS host.** QuickJS on a Pixel 10 Pro. It passes only if all of these hold:

- Durable's storage and env conformance suites pass on the Rust adapters.
- A cloud turn completes, and completes again after a mid-turn kill.
- The model gateway can tag requests with a conversation.
- `InlineCodemodeSandbox` runs on the Rust WebAssembly interpreter.
- The bundled Pi, pi-ai and A2UI SDK code works without `Intl` failures.
- Core boot is under 300 ms.
- Per-turn overhead, excluding model time, is under 50 ms.

On failure: V8 via our own CI build.

**Phase 1: core.**

- Rust core with the message-only `AgentRuntime`.
- Durable on Rust SQLite.
- Broker: grants, approvals, trusted approval UI, audit.
- Egress with origin-bound secrets and the SSRF filter.
- Foreground service and two-path waker.
- One cloud provider via the model gateway.
- Flutter shell with A2UI surfaces (structure plus data).
- Minimal `@pidroid/sdk` and the built-ins (file tools, intents, share).
- Export/backup.

**Phase 2: extensions and code execution.**

- On-device transpile and module loader.
- WebAssembly interpreter plus codemode.
- Extension authoring loop.
- Skills.
- Repository-change handoff and CI rules.

**Phase 3: on-device models (fast follow, OD-11, OD-16).** It opens with three spikes:

- **0.2, engine bake-off.** Gemma 4 E2B, LiteRT-LM (NPU/GPU) against llama.cpp (CPU), on the same fixed 50-case tool-calling set. Bars:
  - at least 90% correct tool calls;
  - "thinking off" honored;
  - at least 15 tok/s decode;
  - at least 200 tok/s prefill.

  Ship whatever passes.
- **0.3, memory.** Find the real limit, and whether it counts per app or per process. Offer E4B only if the limit leaves at least 1.5 GB above its peak.
- **0.4, A2UI format on device.** Express against direct JSON on E2B. Bar: at least 80% first-try success on UI tasks. Choose the faster format among those that pass.

Then: the winning engine(s), the catalog and downloads, step-down retry, and prefix reuse. If no engine passes, ship nothing on-device and keep cloud.

**Phase 4: release readiness.**

- `isolatedProcess` split of the agent runtime.
- Adversarial suite.
- Play-policy review.
- Revisit the remaining security risks.

## 12. Later

- **Privacy labels (OD-15).** Their own investigation and design, after on-device models. Attach at the model gateway.
- **Advisory per-extension permissions (OD-14).** Enforced in the SDK wrapper to catch buggy extensions. Rust remains the boundary.
- **Schema-versioned backups.** A version number on Rust-owned databases, with a backup before an older-version database is opened by newer code (OD-17).
- **Separate inference process,** if spike 0.3 or crash data warrant it.
- **Heavy computation, bash, Python.** `just-bash` in WebAssembly; Pyodide or Jetpack `JavaScriptSandbox` as an out-of-process sandbox.
- **Image processing** (resize, unusual formats).
- **Type-checking** of extensions (`tsc` in a sandbox, or in CI).
- **AG-UI transport,** if the agent ever runs off-device.
- **Multi-device sync,** at the extension-data layer, not harness storage.
- **More device providers** (calendar, contacts, location, notification listener).

## 13. Decision index

**Owner decisions (OD-1 to OD-20):** see the [record](../decisions/2026-11-24-pidroid-next-owner-decisions.md).

**Proposed by the design author:**

- **Runtime and toolchain:**
  - the `specialUse` foreground service;
  - the two-path waker;
  - oxc for transpilation;
  - SQLite secrets wrapped with a Keystore key.
- **Security mechanics:**
  - capability names and the core-only set;
  - the single approval mechanism;
  - the trusted approval UI and channel;
  - origin-bound secret placeholders;
  - the SSRF connect-time check.
- **Storage:**
  - surfaces stored as structure plus data in a Rust table;
  - the VFS mount layout.
- **Models:**
  - one model gateway with a foreground-first queue;
  - step-down retry;
  - the model catalog shipped in the app;
  - the initial model candidates.
- **Code execution:** WebAssembly via a Rust interpreter for codemode.
- **Repository changes:** handoff to a cloud coding agent, with the CI rules.
- **UI:** the shell layout (pending a visual design pass).
- **Phase 0 and Phase 3:** the spike bars.
- **The targets in §4.**

**Left to the implementer:**

- exact crates where several fit (wasmi vs Pulley, `llrt_modules` vs own shims, JSON-Schema code generators);
- how the gateway tag travels (decided in spike 0.1);
- the codemode default for local models;
- visual design details.

## Appendix A: Porting from the current PiDroid

**Port as code (re-homed, not re-wired through Tauri):**

- **UIDT downloader** (`tauri-plugin-file-downloader`, Kotlin). Becomes a plain Android library behind the platform adapter.
- **llama.cpp engine.** From branch `claude/local-llm-llama-cpp-2f5ksi`: Rust plus chat shim plus symbol-check script, and the `LocalLlmEngine` trait shape (Phase 3).
- **LiteRT-LM Kotlin host** (`LiteRtLmEngineHost.kt`). Only if the C API route fails in Phase 3.
- **Rust security code** from `src-tauri/src/`:
  - `fs_bridge.rs` canonicalization and the `mount/` registry;
  - `net_fetch.rs` redirect and re-approval logic;
  - `extension_pins.rs`;
  - `jni_util.rs`;
  - `exports.rs` / `share.rs` FileProvider sharing;
  - the OAuth token-endpoint allowlist.
- **OAuth.** The PKCE and refresh logic from `src/oauth/`, moved to Rust.
- **Model catalog** structure, SoC variant selection, and the Hugging Face revision pinning script.

**Use as input:** the code inventory by role on branch `claude/pidroid-pi-extension-conversion-76p3l3`.

**Lessons to carry (build level):**

- **JNI:**
  - resolve app classes through the cached app class loader, never `FindClass` from a Tokio thread;
  - clear pending Java exceptions before detaching.
- **Android build:**
  - add R8 keep rules for methods only JNI calls;
  - keep Intent extras under the 1 MB Binder limit (use FileProvider URIs, never `root-path`).
- **LiteRT-LM packaging:**
  - the NPU needs `<uses-native-library android:name="libedgetpu_litert.so">` and the bundled `libLiteRtDispatch_GoogleTensor.so`; without them the process aborts;
  - `useLegacyPackaging` for NPU libraries;
  - 16 KB page alignment on Pixel 10;
  - LiteRT-LM 0.14 needed Kotlin 2.4 (K2) and coroutines 1.11 at runtime. Re-check for current versions.
- **Model artifacts and generation:**
  - only Jinja-template-preserving artifacts work;
  - use an app-side stop-token scanner for artifacts with wrong stop tokens;
  - probe and cache backend availability (each failed init costs about 10 s).
- **Correctness:**
  - always settle a provider stream with an error if the engine fails before emitting any event;
  - a failing gate must fail closed;
  - approval is bound to exact arguments, now enforced in Rust.
- **QuickJS:** the asyncify build of quickjs-emscripten crashes on the second sequential host call. Use the sync build plus the deferred-promise pattern.

**Leave behind:**

- Node stubs and OPFS;
- worker IPC proxies;
- the hidden-WebView service and its overlay permission;
- base64 IPC envelopes;
- Stronghold;
- the TUI-derived React UI;
- pi-coding-agent integration;
- the JS-side permission gate.

## Appendix B: Sources

- [Pi Durable README (copy)](../../../egm-review/context/pi-durable-README.md) — upstream: https://github.com/earendil-works/pi
- [A2UI Express spec (copy)](../../../egm-review/context/a2ui-express-spec.md), [A2UI inference formats (copy)](../../../egm-review/context/a2ui-inference-formats.mdx) — upstream: https://github.com/a2ui-project/a2ui
- [PiDroid code survey](../../../egm-review/context/pidroid-code-survey.md), [branch survey](../../../egm-review/context/pidroid-branch-survey.md)
- [Agent harness survey](../../../egm-review/context/research-agent-harnesses.md), [agent-UI protocol survey](../../../egm-review/context/research-agent-ui-protocols.md)
- [V8 on Android and Jetpack JavaScriptEngine](../../../egm-review/context/research-v8-on-android.md)
- [llama.cpp rationale and Ente Ensu](../../../egm-review/context/research-llamacpp-rationale-and-ensu.md)
