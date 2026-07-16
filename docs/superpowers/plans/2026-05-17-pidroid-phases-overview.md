# PiDroid — Phases Overview

**Date:** 2026-05-17  
**Status:** Living document — update when phases are replanned or scope shifts

This document bridges the design spec (`docs/superpowers/specs/2026-05-16-pidroid-design.md`) and the individual phase plans. It records what each phase delivers, what it explicitly defers, why, and how phases connect. Use it when writing a new phase plan to ensure nothing falls through the cracks.

---

## Architecture summary (from spec)

The full Pi stack comes from `@earendil-works/pi-coding-agent` (with `@earendil-works/pi-agent-core` as its peer dep). pi-coding-agent provides tools (via Operations interfaces), session management (`createAgentSession`, `SessionManager`), extension loading (`DefaultResourceLoader`), and the base agent runtime. It is Node.js-only as published; we run it in the WebView via `resolve.alias` Node.js stubs in Vite. Operations interfaces intercept all tool I/O; session/extension file I/O routes through Tauri `fs_bridge` via stubs.

All security enforcement lives in Rust (`approval_policy`, `fs_bridge` path validation, `auth_storage` Stronghold). JS-level permission gating (the `permission-gate` extension) is UX only — Rust is the actual boundary.

---

## Phase statuses

| Phase | Status | Tag |
|-------|--------|-----|
| Phase 1: Hello World | ✅ Done | `v0.1.0-phase1` |
| Phase 2: Real LLM + hand-rolled tools | ✅ Done | `v0.2.0-phase2` |
| Phase 2.5: Replace tools with pi-coding-agent | ✅ Done | — |
| Phase 3: Security + bash | ✅ Done | — |
| Phase 4a: Sessions (OPFS + runtime) | ✅ Done | — |
| Phase 4b: Sessions polish (settings/banner/loader/scrub) | ✅ Done | — |
| Phase 5: Extensions + slash commands + tree | ✅ Done | — |
| Phase 6: Android polish (iOS deferred) | ⏳ Pending | — |
| Phase 7: GitHub Actions CI + APK builds | ✅ Done (pending first GHA run) | — |
| Phase 8a: ChatView Foundations | ⏳ Planned | — |
| Phase 8b: MessageList + Message Renderers | ⏳ Planned | — |
| Phase 8c: Editor Enhancements + Theme Switching | ⏳ Planned | — |
| Phase 9: ExtensionUIHost Full Method Set | ⏳ Planned | — |
| Phase 10: Default Extensions | ⏳ Planned | — |

---

## Phase 1: Hello World (DONE)

**Plan:** `2026-05-17-pidroid-phase-1-hello-world.md`

**Delivers:**
- Tauri 2.x project scaffold (desktop + Android emulator)
- pi-agent-core `Agent` class running in a Web Worker
- Pi RPC protocol (MessageChannel) with typed commands/events
- Mock LLM (`createMockStreamFn`) for deterministic tests
- Minimal terminal-inspired chat UI (send prompt, stream response)
- Integration tests: mock-llm + pi-rpc-roundtrip

**Explicitly deferred to Phase 2+:**
- Real LLM providers, AuthStorage/Stronghold, native tools
- Settings UI, file I/O bridges
- WASM tools, bash, security/approval layer, extensions, sessions, themes, footer

**Spec sections covered:** §3 (framework), §4 (architecture/concurrency model), §5.1 (ChatView/Editor/MessageList skeleton), §5.2 (PiRpcServer/PiRpcClient), §6 (Pi RPC protocol subset: prompt + agent_start/end + message events), §11 (test layers 1-2 partial)

---

## Phase 2: Real LLM + File Bridge (DONE — tools being corrected in 2.5)

**Plan:** `2026-05-17-pidroid-phase-2-real-llm-and-tools.md`

**Delivers:**
- Tauri `fs_bridge` Rust commands (read/write/mkdir/readdir/stat/remove/exists/realpath) with sandbox path validation
- `auth_storage` Rust commands backed by `tauri-plugin-store` (plain JSON, **not** Stronghold)
- `tauri-plugin-http` fetch polyfill in Agent Worker — all HTTPS routes through Rust
- Six native tools: read/write/edit/grep/find/ls — **hand-rolled** (see Phase 2.5 correction below)
- `ExecutionEnvAdapter` with `FileSystem` interface (to be replaced in Phase 2.5)
- Settings UI: API key entry + model selection
- Generic `client.send()` on `PiRpcClient`
- Tool execution events (`tool_execution_start/end`) in Pi RPC protocol
- Test coverage for adapter, tools, round-trip

**Known deviation from spec (corrected in Phase 2.5):**
- Tools were reimplemented from scratch (Path 2) instead of using pi-coding-agent (Path 1).
- `tauri-plugin-store` instead of Stronghold — credentials sit in plain JSON on disk (security gap, addressed in Phase 3).
- `tauri-plugin-http` scope allowlist instead of custom Rust `llm_request` proxy (functional but not the spec's intended shape; addressed in Phase 3).

**Spec sections covered:** §5.2 (ExecutionEnvAdapter partial, AuthStorageAdapter partial), §5.5 (fs_bridge, auth_storage partial), §6 (tool execution events added), §10 (connect-src 'none' enforced; sandbox path validation in Rust)

---

## Phase 2.5: Replace Hand-Rolled Tools with pi-coding-agent (PLANNED)

**Plan:** `2026-05-17-pidroid-phase-2.5-pi-coding-agent-tools.md`

**Goal:** Correct Phase 2's Path 2 mistake. Use pi-coding-agent's real tool implementations via pluggable Operations interfaces backed by Tauri `fs_bridge`. Delete `src/agent/tools.ts`.

**Delivers:**
- `@earendil-works/pi-coding-agent@0.74.0` installed
- Six stub files in `src/stubs/` for Node.js built-ins (`node:fs`, `node:os`, `node:crypto`, `node:url`, `node:events`, `proper-lockfile`, `path-browserify`, `buffer`, etc.)
- `vite.config.ts` `resolve.alias` map for all Node.js stubs
- `ExecutionEnvAdapter` rewritten with per-tool Operations interfaces (`ReadOperations`, `EditOperations`, `WriteOperations`, `GrepOperations`, `FindOperations`, `LsOperations`, `BashOperations`)
- `worker.ts` calling `createCodingTools(VIRTUAL_CWD, { ...operationsAdapters })`
- `tools.ts` and `tools.test.ts` deleted
- Tests rewritten for Operations interfaces
- `bash` tool included but returns an error stub (functional bash deferred to Phase 3)

**Sets up Phase 3 for:** bash just needs `BashOperations.exec` implementation swapped from stub to real ToolPool call.

**Sets up Phase 4 for:** pi-coding-agent is already installed with stubs; adding `createAgentSession` etc. just extends what's already bundled.

**Spec sections covered:** §9 (Tool Architecture — the core of this section), §14 (Node.js stubs decision)

---

## Phase 3: Security + bash

**Prerequisites:** Phase 2.5 complete (pi-coding-agent installed, Operations interfaces in place)

**Goal:** Close the security gaps deferred from Phase 2 and add the bash tool. After this phase, the app is production-ready from a security standpoint.

**Delivers:**

**Security (must land as a unit — partial security is worse than none):**
- `auth_storage` replaced with Tauri Stronghold (encrypted at rest, password-protected). Credential API (`auth_get_credential`, `auth_set_credential`, `auth_list_providers`) unchanged — only the Rust implementation swaps. Existing plain-JSON credentials migrated on first launch. **Note:** OAuth-based credential flows are not supported in Phase 3 (API key entry only); OAuth is Phase 6.
- `approval_policy` Rust module: `request_approval(action, scope)`, `grant_approval(token, scope)`, `revoke_approval`. Per-session in-memory state, persisted per session.
- `fs_bridge` dangerous-path enforcement: writes to extensions dir, approvals ledger, settings, Stronghold require a matching approval token from `approval_policy`.
- `platform_info` Rust command: OS, version, app data dir path. Completes the §5.5 Rust module set.
- `llm_request` custom Rust proxy: replaces `tauri-plugin-http` scope; validates URL against active provider config; returns streaming response back to JS. CSP `connect-src 'none'` remains.
- `extension_ui_request` / `extension_ui_response` Pi RPC plumbing: the wire protocol for agent-to-UI requests and UI-to-agent responses. Phase 3 delivers only the plumbing and implements one method — `request_platform_approval` — which is needed for the approval sheet. Phase 4 completes ExtensionUIHost with all remaining methods. Do NOT deliver a standalone one-off handler; build the full dispatch infrastructure now and add methods incrementally.
- Approval UI for `request_platform_approval`: a native approval sheet invoked when Rust `approval_policy` returns `NeedsApproval`.
- `permission-gate` default extension: JS UX wrapper that prompts the user for bash/write/edit tool calls. (Rust enforcement is the actual gate; this extension provides the user-facing dialog.)

**bash tool:**
- `ToolPool`: 4 reusable Web Workers. `run(toolName, args, env, stdin, cwd)` → `Promise<{stdout, stderr, exitCode}>` with `onChunk` streaming.
- Resource limits on Tool Workers: 256 MB memory cap (worker terminated on exceed); 5-minute hard timeout per invocation; both limits must be killable from the UI mid-execution via `abort_bash`.
- `BashToolEnv`: fetches bundled `.wasm` assets at Agent Worker startup, compiles to `WebAssembly.Module`, holds in memory.
- WASM bundle: `wash.wasm`, `coreutils.wasm`, `findutils.wasm`, `diffutils.wasm`, `ripgrep.wasm` — served via `asset_serving` Tauri command.
- `ToolWorker`: receives `{module, args, env, stdin, cwd, preopens}`, sets up WASI instance via `@bjorn3/browser_wasi_shim`, calls `_start`, streams back stdout/stderr.
- `BashOperations.exec` swapped from stub to real ToolPool delegation.
- `asset_serving` Rust command: exposes bundled WASM files via Tauri resource API.
- WASM smoke tests (spec §11 Layer 4).

**Pi RPC additions (Phase 3):**
- `bash` command: send a bash command directly to the agent execution context
- `abort_bash` command: cancel an in-flight bash execution (also cancels ToolPool worker)
- `get_commands` command: query available slash commands
- `extension_ui_response` command: route UI responses back to agent after `extension_ui_request` events

**Spec sections covered:** §5.2 (BashToolEnv, ToolPool, AuthStorageAdapter full), §5.3 (ToolWorker, WASI filesystem adapter), §5.4 (permission-gate extension), §5.5 (asset_serving, llm_request, approval_policy, platform_info), §6 (bash/abort_bash/get_commands Pi RPC commands; extension_ui_request/response plumbing), §8 (WASM tool bundle), §10 (§10.1–10.7 security enforcement, §10.8 Tool Worker resource limits), §11 (Layer 4 WASM smoke tests)

**Ordering note:** `approval_policy` enforcement MUST land before Phase 4 extension loading. Extensions run with full extension API privileges; without Rust enforcement, a malicious extension can call `fs_bridge` directly.

> **Phase 3c complete (2026-05-19):** bash subprocess shim (`wash → coreutils` via `wasi_ext_spawn` + main-thread tool-worker spawning), 22 WASI fs syscalls implemented (MemFS for `/tmp`, Tauri `fs_bridge` for `/work`), `fs_bridge` dangerous-path enforcement mapped to `ERRNO_PERM` at the WASI layer. Bash on Android can now run wash builtins, dispatch to coreutils for external commands, read/write `/work` files, and run sequential commands. Android smoke suite: 8/11 tests passing; 3 skipped (2 known deferred items + 1 opt-in diagnostic). All other test suites green (498 unit, 16 E2E, 28 Rust).
>
> **Phase 3c-followup (✅ Done — 2026-05-19):** Pipe MemFS sharing (`echo hello | cat` works on Android — commit `b97a12b`) and append redirect lazy-load (`echo line >> file` works) shipped. Tests 8 and 10 of `bash.spec.ts` un-skipped.
>
> **Remaining deferred items (Phase 3c-followup-2, 2026-05-19):**
> - **`env` builtin** — ✅ CLOSED. Implemented as a spawn pseudo-builtin in `wasi-ext-syscalls-impl.ts`: when wash calls `wasi_ext_spawn` with path `/usr/bin/env` (or `/bin/env`), the handler reads `processState.env`, formats as `KEY=VALUE\n` lines, writes to fd 1, and exits 0 — no `coreutils.wasm` needed. `bash.spec.ts` Test 6 un-skipped.
> - **Concurrent pipes** — wash uses sequential file-based pipes. Real concurrent pipes require a different child-process protocol. Out of scope.
> - **Permission gate not wired to WASI fs path** — ✅ CLOSED (as documented-intentional). Rust is the actual security boundary: `fs_bridge::fs_write_file` calls `enforce_approval` before every write; `mapTauriError` maps `NeedsApproval:…` responses to `ERRNO_PERM`. Confirmed solid — see tests in `tests/wasi-fs-impl.test.ts` ("T8: path_open for /work dangerous path"). A JS-side check would be UX-only defence-in-depth and is intentionally deferred per the architecture spec. Comment added to `wasi-fs-tauri.ts` `path_open` handler.
> - **MessagePort late-crash detection** — ✅ CLOSED. `spawnChildWorkerAndRespond` in `worker-tauri-host.ts` now keeps `childWorker.onerror` active after port transfer. Late crashes post `{ type: "crashed" }` through `port2` (→ arrives on `port1` which `spawnViaPort` holds), rejecting the pending run. Unit test added to `tests/worker-tauri-host.test.ts`. TODO in `worker-tauri-proxy.ts` updated.

---

## Phase 4: Sessions + Extensions

> **Phase 4a (✅ Done — 2026-05-17):** `AgentSessionRuntime` + OPFS session JSONL persistence, full session/queue/retry/model Pi RPC surface, ModelRegistry, initial SessionManager boot, OPFS pruning sweep, Android + E2E test coverage. Plan: `2026-05-17-pidroid-phase-4a-sessions.md`.
>
> **Phase 4b (✅ Done — 2026-05-18):** Sessions polish — `OPFSSettingsStorage` (persistent SettingsManager), `OPFSResourceLoader` (replaces NullResourceLoader), `credential_persist_failed` Pi RPC event + `CredentialFailureBanner` UI, `scrubDelta` assistant credential scrubbing, `get_current_settings` RPC command, SettingsView model/thinking-level persistence. Plan: `2026-05-18-phase-4b-sessions-polish.md`.
>
> **Phase 4c+:** Extensions + full §7 surface — see below.

**Prerequisites:** Phase 3 complete (Stronghold in place, approval_policy enforced, permission-gate loaded, extension_ui_request/response plumbing in place)

**Goal:** Full Pi session model and extension system. After this phase, the app matches Pi TUI's core feature set.

**Delivers:**

**Sessions:**
- `AgentSession` component wrapping `createAgentSession()` from pi-coding-agent. **First task of Phase 4:** audit what pi-coding-agent's session JSONL I/O hits at runtime beyond Operations interfaces to confirm our stubs correctly redirect to Tauri `fs_bridge`. If incompatible, fallback is implementing session JSONL persistence ourselves over `fs_bridge`.
- `SessionManager` managing multiple sessions.
- Resource limits: 16 MB JSONL soft-cap per session file (triggers compaction); auto-compaction also triggers at 70% context window utilisation regardless of file size.
- Credential scrubbing (§10.9): session JSONL write paths pattern-match-redact known credential formats (API key prefixes, OAuth bearer tokens, JWT shapes) before writing to disk. Defence-in-depth backstop.
- Session state persists in pi-coding-agent's JSONL format; survives worker restart.
- `SessionList` UI: fuzzy-searchable list + tree view, filter modes, long-press actions (fork/clone/rename/delete/branch-summary).
- Pi RPC server extended with full session and queue commands:
  - Session lifecycle: `new_session`, `switch_session`, `fork`, `clone`, `set_session_name`, `export_html`, `compact`, `set_auto_compaction`, `get_messages`, `get_session_stats`
  - Steering/queue: `steer`, `follow_up`, `set_steering_mode`, `set_follow_up_mode`
  - Retry: `set_auto_retry`, `abort_retry`
  - Model: `cycle_model`, `get_available_models`, `set_thinking_level`, `cycle_thinking_level`
- Pi RPC events: `queue_update`, `auto_retry_start`, `auto_retry_end`, `compaction_start`, `compaction_end`, `extension_error`

**Extensions:**
- `ResourceLoaderAdapter` implementing pi-coding-agent's `DefaultResourceLoader`. Watches `{app_data}/extensions/` and `{app_resources}/system-extensions/`. SHA-256 hash computed at load time.
- Extension approval flow: approval sheet (file name, source, diff vs previous), user taps Approve/Reject/Defer. `.approvals.json` ledger written via Rust-gated `fs_bridge`.
- System extensions pre-populated in approval ledger (signed at build time).
- All default extensions: `permission-gate` (extends Phase 3 basic version with full tool-call blocking API), `todo-write`, `web-fetch`, `web-search`, `mobile-defaults`, `session-share`, `undo-redo`.
- `ExtensionUIHost` full implementation (completing Phase 3's `request_platform_approval` bootstrap): select, confirm, input, editor, notify, setStatus, setWidget, setTitle, setEditorText, setEditorComponent, setWorkingMessage, setFooter, request_platform_approval, open_url.
- `WidgetSlot` components above and below editor — renders extension widgets via `setWidget(key, lines, placement)`.
- Installed extensions Settings view: provenance, approval state, enable/disable per extension.
- Extension event bus: `pi.events`.
- Hot-reload on `/reload`.
- Self-modification cycle (write extension → approval sheet → reload).

**Full §7.1 extension primitive set (v1 must support all):**
- `pi.registerTool({...})` — with `renderCall`, `renderResult`, `onUpdate`, `renderShell: "default"|"self"`
- `pi.registerCommand({...})` — slash commands with arg-completion callbacks
- `pi.registerMessageRenderer(type, renderer)` — custom message types
- `pi.registerShortcut({...})` — keyboard shortcuts (relevant for external keyboards on mobile)
- `pi.registerFlag({...})` — accepted, surfaced via deep-link params in v2
- `pi.registerProvider({...})` / `pi.unregisterProvider(name)` — dynamic LLM provider registration
- **Built-in tool override**: extensions can shadow any of `read`, `bash`, `edit`, `write`, `grep`, `find`, `ls`. Note: the override sits above the Operations adapter layer — it replaces the whole tool, not just I/O.
- `pi.events` shared bus

**Full §7.1 event subscription set:**
- Session: `session_start` (reasons: `initial`, `reload`, `switch`), `session_end`
- Agent: `before_agent_start` (can modify system prompt), `agent_start`, `agent_end`, `turn_start`, `turn_end`
- Messages: `message_start`, `message_update`, `message_end`
- Tools: `tool_call` (with block capability: `{block: true, reason}`), `tool_result`, `tool_execution_start/update/end`
- User input: `input` (can return `{action: "handled"}` or `{action: "transform", text}`)
- User shell: `bash_executed`
- Provider: `provider_request`, `provider_response`
- Resources: `resources_discover` (contributes `skillPaths`, `promptPaths`, `themePaths`)
- Compaction: `compaction_start`, `compaction_end`
- Errors: `extension_error`

**Skills and prompt templates:**
- Loading infrastructure: `resources_discover` events from extensions contribute `skillPaths` and `promptPaths`; files at those paths are loaded and indexed.
- `SkillInvocationMessage` renderer (displayed when a skill is invoked during a session).
- Phase 5's `/` command palette depends on this index being populated.

**Spec sections covered:** §5.1 (SessionList, ExtensionUIHost full, WorkingIndicator, WidgetSlot, SkillInvocationMessage), §5.2 (AgentSession, ResourceLoaderAdapter), §5.4 (all default extensions), §6 (full Pi RPC surface — session/queue/retry/model/extension_ui commands and events), §7 (extension system full — §7.1 all primitives and event subscriptions, §7.3 extension approval, §7.4 self-modification cycle), §10 (§10.8 session resource limits, §10.9 credential scrubbing), §11 (Layer 3 integration tests expanded), §13 (subagent workers architecture-ready but v2)

---

## Phase 5: Full UI

**Prerequisites:** Phase 4 complete (extension events flowing, session switching working, skills/prompt infrastructure populated)

**Goal:** Complete the UI layer to match the spec's full `ChatView` and component set.

**Data dependencies from Phase 4:**
- Footer (token usage, cost, context %) consumes data from Phase 4's `get_session_stats` Pi RPC command.
- `/` command palette depends on Phase 4's skills/prompt-template loading infrastructure (`resources_discover` index).
- Theme hot-swap depends on Phase 4's `themePaths` from `resources_discover`.

**Delivers:**

**Message rendering (spec §5.1 MessageRenderer):**
- `ThinkingBlock`: collapsible, italic, respects `set_thinking_level` / global collapse toggle
- `ToolCallBlock`: status-coloured (pending/success/error), collapsible, honours custom `renderCall`/`renderResult`
- `BashExecutionBlock`: distinct bordered block for `!command`/`!!command`, streaming output, exit code
- `DiffBlock`: word-level intra-line diff highlighting
- `CompactionSummaryCard`, `BranchSummaryCard`, `SkillInvocationMessage` (renderer only — infrastructure from Phase 4)
- `CustomMessage`: extension-registered renderers via `pi.registerMessageRenderer`
- Inline image attachments as `<img>`

**Footer (spec §5.1):**
- Line 1: working dir + git branch + session name
- Line 2: token usage, cost, context %, model, thinking level (data from `get_session_stats`)
- Line 3: extension status entries (sorted by key, via `setFooter`)
- Context % colour-coded (yellow >70%, red >90%); `(sub)` for OAuth subscription; `(auto)` for auto-compaction

**Editor affordances (spec §5.1):**
- `@filename` fuzzy file search
- `/` command palette (built-in + prompt templates from Phase 4 index + skills from Phase 4 + extension autocomplete providers)
- `!command` / `!!command` bash-input prefixes
- Image paste, multi-line submit
- Editor border colour reflects thinking level
- `EditorAutocomplete` with `addAutocompleteProvider` extension hook

**Theme system:**
- `ThemeProvider`: colour-token-based (~50 tokens matching Pi TUI). Hot-swappable on `/reload` via Phase 4's `themePaths`.
- Theme picker in Settings.

**Header:**
- Session name, model, thinking-level indicator
- Title settable via extension `setTitle`

**Spec sections covered:** §5.1 (ChatView full — all remaining UI components not covered by Phase 4)

---

## Phase 6: Android Polish (iOS deferred)

**Prerequisites:** Phase 5 complete (full UI in place)

**Goal:** Play Store quality on Android. iOS is explicitly deferred — Android-only is sufficient for the near term.

**Delivers:**
- Tauri WebDriver integration tests (spec §11 Layer 5) — removed 2026-05-24: WebKitGTK automation mode (`TAURI_WEBVIEW_AUTOMATION=true`) silently blocks ES module execution regardless of protocol; unfixable at the application layer. Coverage provided by Playwright E2E + Android emulator suite.
- Real-Android-device smoke tests beyond the emulator (spec §11 Layer 6).
- Performance profiling: message list virtualisation at scale, Worker startup time, WASM module load time.
- Background session architecture (spec §4): Agent Worker moves to a hidden WebView hosted by a foreground Android Service; UI ↔ Agent transport becomes Tauri IPC. `PiRpcClient` reconnection path (already designed in `client.ts:67`).
- Deep-link handling: `pidroid://oauth-callback` for OAuth (spec §10.7).
- OAuthFlow: Tauri WebView plugin window for OAuth, isolated from the agent WebView, CSP allows only the IdP domain.

**Explicitly deferred:**
- iOS target (Tauri iOS plugin, WKWebView). Tracked for "Phase 6+" or whenever an iOS push happens. JS code is portable; the Rust + Tauri side will need iOS-specific adapters.

**Spec sections covered:** §4 (background-session readiness), §10.7 (deep-link, OAuthFlow), §11 (Layers 5-6), §13 (background sessions). iOS bits from §13 are deferred.

---

## Phase 7: GitHub Actions CI + APK builds

**Prerequisites:** Phase 5 complete; GitHub repo set up (✅ at `garyp/pidroid`).

**Goal:** Every PR runs the test matrix automatically; manual dispatch builds a debug APK artifact; tagged releases publish the debug APK to GitHub Releases.

**Delivers:**
- **PR CI workflow (`ci.yml`):** runs typecheck (`tsc --noEmit`), Rust check (`cargo check`), unit tests (`vitest run`), Playwright E2E (`test:e2e`), and `cargo test` on every PR + push to main.
- **Android emulator job (`android.yml`):** nightly cron + `workflow_dispatch`. Spins up an x86_64 emulator via `reactivecircus/android-emulator-runner@v2`, runs `npm run test:android:bash`.
- **APK build workflow (`build-apk.yml`):** `workflow_dispatch` → uploads debug APK as workflow artifact; `push: tags: ['v*.*.*']` → additionally attaches to a GitHub Release. Fast suite gates APK build (`needs: test`). **Debug APKs only** (no signing). **64-bit only**: `aarch64-linux-android` + `x86_64-linux-android`.
- **WASM bundle handling in CI:** `npm run wasm:fetch` runs in CI to grab pinned `wash.wasm`, `coreutils.wasm` from upstream releases per the lockfile. Cache the fetched bundle by lockfile hash so subsequent runs are fast.
- **`scripts/extract-version.sh`**: reads `package.json` version, validates against git tag in tag contexts.

> **Phase 7 (✅ Done — 2026-05-19):** All three workflow files written + pushed. `--target` multi-flag syntax confirmed via `tauri android build --help`. `scripts/extract-version.sh` tested locally. README CI badges added. AGENTS.md CI cadence note added. GHA run not yet triggered (user will do via workflow_dispatch).

**Spec sections covered:** spec §11 Layer 5/6 (CI integration tests), §13 (release packaging).

---

## JavaScript execution tool (parallel track, own spec)

Added after Phase 10 planning, tracked in its own design spec rather than renumbered into the phases above: [`docs/superpowers/specs/2026-07-14-javascript-tool-design.md`](../specs/2026-07-14-javascript-tool-design.md) (own Phase 1–4 numbering). Phase 1 delivered the QuickJS-in-Worker `javascript` tool alongside `bash`. Of that spec's Phase 3 ("capability growth"), **`fetch` is delivered** as of Phase 2B (plan: `2026-07-15-javascript-fetch-phase-2b.md`) — a non-streaming, WHATWG-aligned `fetch`/`Headers`/`Request`/`Response` guest surface, every request gated per-origin through the Rust `net_fetch` command and the existing `ApprovalStore` (see `docs/architecture/security.md` § Network access). Streaming and the remaining Fetch surface are deferred to Phase 2C (plan: `2026-07-15-javascript-fetch-phase-2c-streaming.md`).

---

## Cross-cutting concerns (not phase-specific)

These should be checked at each phase's done-criteria:

| Concern | When it lands | Notes |
|---|---|---|
| `connect-src 'none'` CSP | Phase 2 ✅ | Must never regress |
| Sandbox path validation in Rust | Phase 2 ✅ | Must never regress |
| Credentials in Stronghold | Phase 3 | Phase 2 has plain JSON — this is the top security gap |
| Approval policy enforcement | Phase 3 | Must land before extensions in Phase 4 |
| Test suite (Layers 1-2) per commit | Phase 1 ✅ | Maintained continuously |
| Rust tests (`cargo test`) | Phase 2 ✅ | Maintained continuously |
| WASM smoke tests | Phase 3 | Added when WASM bundle lands |
| Integration tests (Layer 3) | Phase 1 partial ✅, expanded each phase | |

---

## How phases connect

```
Phase 1 (scaffold)
  └─ Phase 2 (real LLM + tools foundation)
       └─ Phase 2.5 (correct tools to use pi-coding-agent)
            └─ Phase 3 (security + bash) ← approval_policy must precede Phase 4
                 └─ Phase 4 (sessions + extensions) ← extension API needs security in place
                      └─ Phase 5 (full UI) ← some UI depends on extension events
                           └─ Phase 6 (iOS + polish)
                 ├─ Phase 8a (ChatView foundations — theme tokens, Header, Footer, WorkingIndicator, WidgetSlot)
                 │    ├─ Phase 8b (MessageList + message renderers)
                 │    │    └─ Phase 8c (Editor enhancements + theme switching)
                 │    └─ Phase 9 Tasks 2–4 (confirm/select/input/notify/open_url — independent of Phase 8)
                 │         └─ Phase 9 Tasks 5–7 (setTitle/setWidget/setEditorText/etc. — depend on Phase 8a)
                 │              └─ Phase 10 (default extensions — gates on Phase 9 Tasks 2+4 for confirm/notify)
```

**Phases 8/9/10 plans** (created 2026-05-21):
- Phase 8a: `2026-05-21-phase-8a-chatview-foundations.md` — 7 tasks (UX doc, theme tokens, Header, Footer, WorkingIndicator, WidgetSlot, E2E)
- Phase 8b: `2026-05-21-phase-8b-message-renderers.md` — 10 tasks (ChatEntry union, all message renderer components, E2E)
- Phase 8c: `2026-05-21-phase-8c-editor-and-journeys.md` — 7 tasks (!cmd prefix, @file, image paste, autocomplete, theme switching, E2E)
- Phase 9: `2026-05-21-phase-9-extension-ui-host.md` — 10 tasks (all 13 remaining ExtensionUIHost methods)
- Phase 10: `2026-05-21-phase-10-default-extensions.md` — 12 tasks (6 default extensions + approval ledger + E2E)

**Investigating pi-coding-agent session compatibility (Phase 4 entry task):** When Phase 4 begins, the first task is to audit what pi-coding-agent's `createAgentSession` hits at runtime beyond what Operations interfaces cover (specifically: JSONL session file writes, `proper-lockfile` usage, settings persistence). The stub and Tauri bridge strategy must be confirmed before writing the Phase 4 plan. If `createAgentSession` is incompatible with browser+stubs in ways we can't bridge, the fallback is to keep using the bare `Agent` class for sessions (implementing session JSONL persistence ourselves over `fs_bridge`). This is the one known architectural risk that can't be resolved until Phase 4 begins.
