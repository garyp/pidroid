# PiDroid code inventory, by role

**Date:** 2026-07-30
**Status:** Survey — input to the "what can become a Pi extension?" question. No decisions here.
**Method:** Every source directory walked; each file classified by *what job it does*, not where it lives. Line counts from `wc -l` at commit `5d6222f`.

## Why this exists

The goal behind the survey: shrink the app-bundled core so more behaviour can be iterated on without an APK rebuild. Answering that needs an honest map first — the code splits into more than "Rust boundary" and "React screens", and several of the middle categories are the interesting ones.

## Totals

| Tree | Files | Lines |
|---|---:|---:|
| `src/` (TypeScript/TSX) | 197 | 32,163 |
| `src-tauri/src/` (Rust) | 27 | 6,142 |
| `src-tauri/plugins/` (Rust + Kotlin) | 17 | 3,573 |
| `src-tauri/android/` (Kotlin) | 3 | 1,303 |
| `scripts/` (shell) | 6 | 992 |
| `tests/` | 304 | 56,580 |

Production code excluding tests: **~44,200 lines.**

## The roles

Eight categories. The first four are structurally ineligible to be extensions; the last four are where the question actually lives.

| Role | Meaning | Extension-eligible? |
|---|---|---|
| **BOUNDARY** | Enforces the security perimeter. Rust-owned by design. | No — the boundary can't live inside what it contains |
| **HOST** | Process/thread/WebView coordination: workers, IPC bridges, the foreground service. | No — this *is* the substrate extensions run on |
| **PORT** | Makes `pi-coding-agent` run at all in a WebView: Node stubs, OPFS filesystem, resource/settings/credential storage. | No — the runtime itself |
| **PROTOCOL** | PiDroid's own worker↔UI RPC contract and its server. | No, but its *size* is a dependent variable |
| **SCREEN** | React UI screens. | Deferred — blocked on extension UI capability |
| **REPLICA** | Reimplements upstream pi functionality that only ships in TUI form. | **Yes — the strongest candidates** |
| **FEATURE** | New capability that doesn't exist upstream at all. | Mixed — split per feature |
| **EXT** | Already written against `ExtensionAPI`. | **Already there** — but compiled in, so still needs a rebuild |

---

## `src-tauri/src/` — Rust (6,142 lines) — BOUNDARY + HOST

| File | Lines | Role | What it does |
|---|---:|---|---|
| `net_fetch.rs` | 1,275 | BOUNDARY | Per-origin approval-gated HTTP for the `javascript` tool and `pi.fetch`. Checks the origin at the initial request *and every redirect hop*; strips `Authorization`/`Cookie` cross-origin; pull-based streaming registry. |
| `service_ipc.rs` | 685 | HOST | Bridges the service WebView (raw Android WebView, no Wry init script) to real Tauri command dispatch. String-only in both directions; raw results base64-wrapped. |
| `fs_bridge.rs` | 656 | BOUNDARY | All Rust-served file I/O, confined to `app_data_dir/workspace`. Hard-refuses JS-only mounts. |
| `oauth_window.rs` | 350 | BOUNDARY | System-browser OAuth per RFC 8252; token exchange/refresh against a static endpoint allowlist. |
| `service_lifecycle.rs` | 322 | HOST | Start/stop the foreground service, relay Pi RPC between UI and service WebViews. |
| `exports.rs` | 264 | FEATURE | Session export to the cache dir, pruned there (deliberately outside the fs sandbox — see the file header for the FileProvider reasoning). |
| `approval_policy.rs` | 263 | BOUNDARY | The `ApprovalStore`: `(action, target)` grants with Once/Session/Project lifetimes. |
| `lib.rs` | 194 | HOST | Command registry, plugin wiring, mount table, service-invoke key setup. |
| `jni_util.rs` | 175 | HOST | JNI hazards (FindClass thread visibility, attach/detach discipline). |
| `binary_envelope.rs` | 167 | HOST | Length-prefixed meta+payload framing; must byte-match `src/lib/binary-envelope.ts`. |
| `llm_request.rs` | 161 | BOUNDARY | LLM streaming proxy, hardcoded 7-provider host allowlist + single active-provider pin. |
| `extension_pins.rs` | 149 | BOUNDARY | Rust-owned pin ledger (content hash + capabilities per extension), stored outside the agent-reachable sandbox so a prompt-injected agent can't forge it. |
| `share.rs` | 131 | FEATURE | Android `ACTION_SEND` share sheet. |
| `deep_link.rs` | 84 | HOST | `pidroid://` scheme; Android path routes through Kotlin to dodge a tao JNI panic. |
| `external_url.rs` | 73 | BOUNDARY | `open_url`, https-only. |
| `platform_info.rs` | 31 | HOST | Platform probe. |

**Verdict:** stays. Two files are worth noting for the extension question — `llm_request.rs`'s hardcoded allowlist and `oauth_window.rs`'s static endpoint list are what make third-party remote providers *impossible today* regardless of capability grants (already diagnosed in the 2026-07-25 local-LLM userspace design). Any "extensions can register their own provider" story depends on folding those onto `approval_policy.rs`.

## `src-tauri/android/` — Kotlin shadow dir (1,303 lines) — HOST

| File | Lines | What it does |
|---|---:|---|
| `AgentService.kt` | 819 | Foreground service hosting the agent worker in a hidden WebView so sessions survive backgrounding. Notification, lifecycle, `TauriIpcBridge` JavascriptInterface. |
| `MainActivity.kt` | 286 | Captures `pidroid://` VIEW intents and dispatches a CustomEvent into the WebView, bypassing tao's crashing JNI intent path. |
| `MainWebViewHolder.kt` | 198 | Process-global singleton routing service IPC results back from Rust via JNI. |

**Verdict:** stays. This is the substrate.

## `src-tauri/plugins/` (3,573 lines) — FEATURE (native)

| Plugin | Lines | What it does |
|---|---:|---|
| `tauri-plugin-local-llm` | 2,113 | LiteRT-LM engine host (Kotlin, 1,209 lines) + plugin surface. On-device inference. |
| `tauri-plugin-file-downloader` | 1,460 | Resumable downloads with sha256 pinning, for model artifacts. |

**Verdict:** stays native, but the *JS side* that drives them is a different story (see `local-model-provider`, below).

---

## `src/agent/` — the worker (13,828 lines)

The biggest single directory, and the most mixed.

### Worker top level (5,697 lines)

| File | Lines | Role | What it does |
|---|---:|---|---|
| `pi-rpc-server.ts` | 1,762 | PROTOCOL | 60+ RPC command handlers + event translation from `AgentSessionEvent` to wire events. The single widest core surface. |
| `worker.ts` | 974 | HOST/PORT | Worker boot: import-order preamble, mount snapshot, driver registry, OPFS init, tool construction, `ModelRuntime`, resource loader, built-in extension list, session factory, session prune sweep. |
| `opfs-resource-loader.ts` | 462 | PORT | `ResourceLoader` over OPFS: skills, prompts, themes, AGENTS.md, and the extension loader (CJS shim + hash-pin check + capability wrap). |
| `extension-host.ts` | 410 | PORT | The capability wrapper around `ExtensionAPI`. Method gating, `registerProvider` validation, `pi.ui` tree-builder injection. |
| `opfs-fs-root.ts` | 254 | PORT | OPFS root accessor + sync-handle pool. |
| `worker-tauri-proxy.ts` | 228 | HOST | Worker-side `__TAURI_INTERNALS__` stub (Android WebViews don't inject it into workers). |
| `service-tauri-internals.ts` | 221 | HOST | Same problem, different WebView — the service page's Tauri stub. |
| `execution-env-adapter.ts` | 170 | PORT | pi's `ReadOperations`/`EditOperations`/… backed by Tauri fs commands. |
| `stronghold-auth-storage.ts` | 155 | PORT | pi-ai `CredentialStore` over Tauri Stronghold. |
| `js-tool.ts` | 151 | FEATURE | Output formatting for the `javascript` tool. |
| `llm-fetch.ts` | 146 | PORT | `globalThis.fetch` replacement routing to `llm_request`. |
| `mock-llm.ts` | 133 | (test) | Canned SSE responses behind `PIDROID_MOCK_LLM`. |
| `opfs-settings-storage.ts` | 117 | PORT | pi `SettingsStorage` over OPFS sync handles. |
| `auth-interaction.ts` | 103 | PORT | Auth prompt bridging to the UI. |
| `frontmatter.ts` | 77 | REPLICA | YAML-ish frontmatter parser (upstream uses the `yaml` dep; we hand-rolled a subset). |
| `extension-capabilities.ts` | 60 | PORT | Capability vocabulary, manifest parsing, ctx scoping. |
| `session-guards.ts` | 59 | FEATURE | Size-cap auto-compaction + credential scrubbing on session writes. |
| `gate-tool-def.ts` | 47 | FEATURE | Wraps tool definitions with the permission gate. |
| `session-compactor.ts` | 44 | REPLICA | Custom-entry history compaction (upstream has its own compaction; this is the widget-entry variant). |
| `prime-session-handles.ts` | 30 | PORT | OPFS handle priming for session files. |
| `prompt-args.ts` | 22 | REPLICA | `$1`/`$@`/`$ARGUMENTS` substitution — a reimplementation of upstream's prompt-template argument handling. |
| `extension-hash.ts` | 13 | PORT | sha256 for the pin ledger. |

### `src/agent/js-engine/` (3,350 lines) — FEATURE

QuickJS-WASM sandbox for the `javascript` tool, which is PiDroid's stand-in for `bash` (there is no bash tool — `worker.ts` builds read/write/edit/grep/find/ls/javascript and disables pi's built-ins). Includes a hand-written guest-side WHATWG runtime: `streams.ts` (372), `formdata.ts` (341), `messages.ts` (338), `headers.ts` (121), `fetch.ts` (119), `blob.ts` (116), `abort.ts` (112), `codecs.ts` (101), `fs.ts` (69). Host side: `quickjs-engine.ts` (599), `manager.ts` (458), `net-host-api.ts` (165), `types.ts` (280).

This is the largest single *feature* in the codebase and it exists nowhere upstream.

### `src/agent/widgets/` (1,275 lines) — FEATURE

Worker-side A2UI tree builders (`tree.ts`, 472) plus widget classes (checklist, form, progress, card), surface/slot runtimes, and the `@pidroid/widgets` extension-facing API. This is the machinery that lets an extension paint UI without React. Its counterpart is `src/ui/a2ui/`.

### `src/agent/fs-drivers/` (901 lines) — PORT

`opfs.ts` (593) — the OPFS-backed sync driver: sync-handle pool, shadow tree, deferred-write buffer. `opfs-state.ts` (245), `opfs-async.ts` (63).

### `src/agent/mount/` (428 lines) — BOUNDARY (JS half)

TS mirror of the Rust mount table plus the per-layer dispatcher and layer policy. Decides, per mount and per layer, whether a call goes to a JS driver or to Rust.

### `src/agent/local-llm/` (870 lines) — FEATURE

`event-adapter.ts` (387), `request-mapping.ts` (284), `response-text-scanner.ts` (199). Pure adapters between pi-ai's streaming contract and the LiteRT-LM plugin's event shape. Consumed by the `local-model-provider` extension.

---

## `src/ui/` — React, main thread (8,622 lines) — SCREEN + PROTOCOL

| File | Lines | Notes |
|---|---:|---|
| `LocalModelSection.tsx` | 1,089 | Model download/verify/delete/monitor. Talks directly to both native plugins. Deliberately one component, no abstraction layers. |
| `ChatView.tsx` | 1,032 | The main surface: message stream, input, slash routing, approval sheets, extension UI dispatch. |
| `SettingsView.tsx` | 596 | Model/provider/thinking-level/auth/service settings. |
| `Editor.tsx` | 415 | Input editor, `@file` autocomplete trigger. |
| `SessionTree.tsx` | 395 | Session tree with rename/fork/export/delete. |
| `DiagnosticsView.tsx` | 375 | Build info, fs probes, mount snapshot. |
| `ExtensionUIHost.tsx` | 316 | Renders `ExtensionUIContext` requests (select/confirm/input/notify/editor) as mobile sheets. |
| `extension-ui-handlers.ts` | 295 | The dispatch side of the same. |
| `renderers/` | 1,049 | Assistant/user/custom message renderers, tool-call blocks, diffs, thinking, images, A2UI surface container. |
| `a2ui/` | 449 | The A2UI catalog (14 components) + surface stores + wire types. **This is the ceiling on extension-authored UI.** |
| `syntax/` | 180 | Highlighting + markdown. |
| everything else | ~2,400 | Sheets, toasts, header/footer, hooks, registries, slash router. |

**Note on the ceiling:** `a2ui/catalog.tsx` is compiled into the React bundle. An extension can compose `Text`/`Row`/`Column`/`Button`/`Card`/`Image`/`Icon`/`Divider`/`ProgressBar`/`CheckBox`/`TextField`/`ChoicePicker`/`DateTimeInput`/`Slider` into arbitrary trees and claim one of six slots (`header`, `footer`, `above-chat`, `above-input`, `overlay`, `sidebar`) — but it cannot add a component type without a rebuild.

## `src/extensions-default/` (1,895 lines) — EXT (compiled in)

Already written against `ExtensionAPI`, registered as built-in TS factories at `worker.ts:459`, and therefore still requiring an APK rebuild to change.

| Extension | Lines | Capabilities | Role |
|---|---:|---|---|
| `local-model-provider.ts` | 533 | `register-provider` | FEATURE — registers on-device models via `streamSimple`, reaching the LiteRT plugin through a worker-injected `invoke` no user extension has |
| `todo.ts` | 253 | `ui`, `register-tool`, `register-command` | REPLICA — upstream's `todo` example, re-done because pi-tui's `TodoListComponent` is terminal-only |
| `sample-slot-widget.ts` | 197 | `ui`, `register-command` | sample |
| `web-fetch.ts` | 193 | `register-tool`, `network` | REPLICA — upstream has a fetch tool; this one goes through Rust `net_fetch` |
| `cache-miss.ts` | 154 | — | REPLICA — **ported verbatim** from pi-coding-agent 0.80.10 |
| `sample-progress/checklist/form/formatting` | 293 | `ui`, `register-command` | samples |
| `cache-miss-notices.ts` | 60 | `ui` | FEATURE — surfaces cache-miss detection as chat notices |
| `undo-redo.ts` | 56 | `ui`, `register-command` | REPLICA — `/undo`, `/redo` checkpoints |
| `permission-gate.ts` | 49 | — | FEATURE — the tool approval gate |
| `anthropic-oauth-provider.ts` | 39 | `register-provider`, `network` | FEATURE — Claude Pro/Max OAuth (upstream's bundled OAuth is Node-only and CSP-blocked here) |
| `test-image-tool.ts` | 35 | `register-tool` | test-only |
| `mobile-defaults.ts` | 27 | — | FEATURE — mobile-sensible defaults |

## `src/stubs/` (1,517 lines) — PORT

Node polyfills so pi-coding-agent runs in a WebView, applied via `vite.config.ts` aliases: `node-fs.ts` (426, the layer-1 dispatcher), `llm-fetch-mock.ts` (411, test), `process-shim.ts` (133), `pi-tui.ts` (116, stubbing the whole terminal UI package), plus `node-fs-promises`, `pi-ai-oauth`, `pi-coding-agent-image-resize`, `node-readline`, `node-module`, `node-worker-threads`, `proper-lockfile`, `node-stream`, `node-crypto`, `node-string-decoder`, `node-child-process`, `jiti-static`, `node-url`, `node-os`, `opfs-paths`, `empty`.

Pure cost-of-running-pi-in-a-browser. Not extension material under any design.

## `src/oauth/` (1,322 lines) — FEATURE, main thread

`anthropic-flow.ts` (285), `callback-handler.ts` (214), `refresh.ts` (209), `token-http.ts` (109), `google.ts` (108), `flow.ts` (100), `registry.ts` (95), `pkce.ts` (87), `types.ts` (83). Deep-link OAuth for mobile — exists because upstream's OAuth is Node-only, module-global, and CSP-blocked in a WebView. Consumed by `App.tsx`, `SettingsView.tsx`, `worker.ts`, and the `anthropic-oauth-provider` extension.

## `src/lib/` (1,098 lines) — HOST

`worker-tauri-host.ts` (229, main-thread side of the worker proxy), `deep-link.ts` (163), `oauth-interaction-bridge.ts` (162), `service-transport.ts` (155), `auth.ts` (118), `binary-envelope.ts` (80), `scrub-credentials.ts` (58), `local-llm-settings.ts` (55), `needs-approval.ts` (26), `binary-marshal.ts` (26).

## `src/pi-rpc/` (1,534 lines) — PROTOCOL

`types.ts` (795) — the wire contract, 60+ commands and ~40 event variants. `client.ts` (739) — the main-thread client.

## `src/local-llm/` (417 lines) — FEATURE

`catalog.ts` (357) — the static model catalog. `select-variant.ts` (60) — per-SoC artifact selection. Shared between `LocalModelSection.tsx` and the `local-model-provider` extension.

## Root files (1,371 lines)

`App.tsx` (863) — HOST/SCREEN. Boots the worker or service transport, attaches the Tauri host, wires deep links, owns tab state and all extension-UI state (title, working message, footer entries, widgets). `test-seam.ts` (285) — test. `agent-only-entry.ts` (145) — HOST, the service WebView's boot path. `main.tsx` (58).

---

## Rollup

| Role | Approx. lines | Share |
|---|---:|---:|
| PORT (running pi in a WebView) | ~9,400 | 21% |
| FEATURE (new capability, no upstream equivalent) | ~9,200 | 21% |
| SCREEN (React UI) | ~8,600 | 19% |
| BOUNDARY (Rust + mount policy) | ~5,000 | 11% |
| HOST (WebViews, workers, IPC, JNI, service) | ~4,800 | 11% |
| PROTOCOL (Pi RPC contract + server) | ~3,300 | 7% |
| EXT (already extensions) | ~1,900 | 4% |
| REPLICA (upstream functionality re-done for mobile) | ~800 | 2% |
| test seams / mocks | ~1,200 | 3% |

## Observations

1. **REPLICA is small.** Only ~800 lines re-do upstream behaviour, and most of it is *already* in `extensions-default`. "Stop reimplementing pi" is not where the core's mass is.

2. **PORT + HOST is 32%** and is structurally ineligible. Making pi run in a WebView on Android — Node stubs, OPFS filesystem, two Tauri-internals shims, the service IPC bridge — is the price of the platform. None of it can become an extension.

3. **FEATURE is the largest movable category, and it is dominated by one thing.** The `javascript` tool's QuickJS engine plus its hand-written guest runtime is 3,350 lines — 36% of all FEATURE code. It has a natural extension shape (`registerTool`) but needs host primitives (WASM instantiation, MessagePort transfer, `net_fetch`) that no capability currently exposes.

4. **The already-extensions are already extensions.** 1,895 lines across 14 features are written correctly against `ExtensionAPI` and still need a rebuild purely because `worker.ts` imports them. That gap is delivery, not architecture.

   And the delivery mechanism already exists — for the *agent*. `/home/user/.pi/resources` is mounted `READ_WRITE_APPROVAL` (`lib.rs:165`), so the agent's own `write` tool can write `resources/extensions/<name>.js`; `LayerDispatcher.writeFile` recognises the path (`EXT_BUNDLE_RE`), parses the capability manifest, shows an approval sheet listing the requested capabilities, records the pin, and `/reload` activates it. That is upstream's write-plus-reload flow, containment added — exactly what the 2026-07-21 extension-authoring security design set out to build, and it works today.

   What is missing is a **human** install path: no way for a person to import a bundle from a URL, a file, or the Android share sheet without asking the agent to write it. Moving the built-ins out of the app bundle needs that path, plus a decision about how first-party extensions ship (seeded into OPFS on first boot? fetched? bundled-but-overridable?) and what happens on app upgrade when a user has edited one.

5. **Two hardcoded allowlists cap how far extensions can go.** `llm_request.rs`'s 7-provider host list and `oauth_window.rs`'s endpoint list mean an extension-registered provider with a new id gets an empty host set and cannot stream at all. Diagnosed in the 2026-07-25 local-LLM userspace design; unchanged since.

6. **Extension UI has a hard ceiling at the catalog.** Six slots and 14 component types, both compiled into the React bundle. Moving a screen into an extension only avoids future rebuilds if that screen never needs a fifteenth component type.
