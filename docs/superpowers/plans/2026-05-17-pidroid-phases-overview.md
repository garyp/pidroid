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
| Phase 2.5: Replace tools with pi-coding-agent | 🔧 Planned | — |
| Phase 3: Security + bash | ✅ Done (infrastructure) | — |
| Phase 4a: Sessions (OPFS + runtime) | ✅ Done | — |
| Phase 4b: Sessions polish (settings/banner/loader/scrub) | ✅ Done | — |
| Phase 4c–z: Extensions + full §7 surface | ⏳ Pending | — |
| Phase 5: Full UI | ⏳ Pending | — |
| Phase 6: Mobile polish + iOS | ⏳ Pending | — |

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

> **Phase 3b infrastructure complete (2026-05-19):** `asset_serving`, WASM bundle layout, `BashToolEnv` (JSPI probe + module cache), `ToolPool` (4 workers, abort, timeout), `tool-pool-protocol`, `wasi-fs-tauri` (fd_read/fd_write + 22 stubs), and `tool-worker/entry.ts` (real WASI + JSPI integration) all landed (commits `8e43cea`–`3de3c4e`). All three test suites green (264 unit, 14 E2E, 12 Android). **Deferred to Slice 4c / Phase 3 follow-up:** full WASI fs syscall implementations — `path_open`, `fd_close`, `fd_seek`, `fd_tell`, `fd_sync`, `fd_datasync`, `fd_filestat_get`, `fd_filestat_set_size`, `fd_filestat_set_times`, `path_filestat_get`, `path_filestat_set_times`, `path_create_directory`, `path_remove_directory`, `path_unlink_file`, `path_rename`, `path_link`, `path_readlink`, `fd_allocate`, `fd_fdstat_set_flags`, `fd_readdir`, `fd_pread`, `fd_pwrite` (22 syscalls total) — all marked `TODO(phase-3b/T5)`. Real WASM binaries (`wash.wasm`, `coreutils.wasm`, `findutils.wasm`, `diffutils.wasm`, `ripgrep.wasm`) not yet sourced; bash tool degrades gracefully when JSPI or binaries are absent.

> **Phase 3 known limitation — bash can only run wash builtins.** WASI WASM modules cannot spawn other WASM modules; that capability has to come from the host via custom imports (a subprocess shim that intercepts wash's exec/spawn requests, instantiates another tool worker for coreutils/findutils/diffutils/ripgrep, and pipes stdin/stdout/stderr between them). Until that shim lands, wash can only run its own builtins (`exit`, `cd`, `set`, `unset`, `export`, ...). External commands like `echo`, `ls`, `cat` fail with "failed to find a pre-opened file descriptor". `coreutils.wasm` is bundled but inert from the LLM's perspective until subprocess support exists. The smoke test `tests/android/bash.spec.ts` locks in this current behavior (asserts the error message + non-zero exit); replace those assertions when the subprocess shim lands.

> **Phase 3 follow-up scope** (not yet planned in a dedicated doc): (a) the 22 stubbed WASI fs syscalls above, (b) host-side subprocess spawning so wash can dispatch to coreutils + friends, (c) wiring permission-gate's dangerous-path checks into the WASI fs path. (a) is mechanical syscall implementation; (b) is the real design problem — see commit `466f96d` for the prior coreutils-direct-dispatch workaround that was reverted because it duplicated shell parsing in JS. Naming TBD.
>
> **Phase 3 known limitations — consolidated:**
> 1. **Bash limited to wash builtins.** External commands (`echo`, `ls`, `cat`, etc.) fail with "failed to find a pre-opened file descriptor" until the host-side subprocess shim lands (see item (b) above).
> 2. **22 WASI fs syscalls return NOTSUP.** `path_open`, `fd_close`, `fd_seek`, `fd_tell`, `fd_sync`, `fd_datasync`, `fd_filestat_get`, `fd_filestat_set_size`, `fd_filestat_set_times`, `path_filestat_get`, `path_filestat_set_times`, `path_create_directory`, `path_remove_directory`, `path_unlink_file`, `path_rename`, `path_link`, `path_readlink`, `fd_allocate`, `fd_fdstat_set_flags`, `fd_readdir`, `fd_pread`, `fd_pwrite` — all stubbed as `TODO(phase-3b/T5)` in `wasi-fs-tauri.ts`.
> 3. **MessagePort cannot detect late post-eval tool-worker crashes.** `worker-tauri-host.ts`'s `worker.onerror` catches startup failures, but a crash that occurs after `entry.ts` has evaluated (i.e. during a run) can only be signalled via the `{ type: "crashed" }` protocol message — which entry.ts may not send if the crash is catastrophic. See TODO in `src/agent/worker-tauri-proxy.ts`.
> 4. **Permission gate does not enforce on the WASI fs path.** The `permission-gate` extension fires at the agent tool layer (via `gateToolDef`). WASI syscalls that reach `wasi-fs-tauri.ts` bypass it; the actual security boundary is Rust (`fs_bridge` path validation + `approval_policy`). Wiring JS-level permission checks into the WASI syscall layer is item (c) above.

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

## Phase 6: Mobile Polish + iOS

**Prerequisites:** Phase 5 complete (full UI in place)

**Goal:** App Store quality on Android; iOS target added.

**Delivers:**
- iOS target: Tauri iOS plugin, WKWebView (WASM-compatible), Rust uses Tauri iOS plugin facilities. JS code unchanged.
- Playwright + Tauri WebDriver integration tests (spec §11 Layer 5): cold launch → settings → chat → permission flow → tool result → session switch.
- Cross-platform smoke tests on Android device + iOS simulator (spec §11 Layer 6).
- Performance profiling: message list virtualisation at scale, Worker startup time, WASM module load time.
- Background session architecture (spec §4 background-session readiness): Agent Worker moves to hidden WebView hosted by a foreground Android Service; UI ↔ Agent transport becomes Tauri IPC. `PiRpcClient` reconnection path (already designed). iOS limited — local notifications when agent emits `agent_end`.
- Deep-link handling: `pidroid://oauth-callback` for OAuth (spec §10.7).
- OAuthFlow: Tauri WebView plugin window for OAuth, isolated from agent WebView, CSP allows only IdP domain.

**Spec sections covered:** §4 (background-session readiness), §10.7 (deep-link, OAuthFlow), §11 (Layers 5-6), §13 (iOS target, background sessions as v2 features)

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
```

**Investigating pi-coding-agent session compatibility (Phase 4 entry task):** When Phase 4 begins, the first task is to audit what pi-coding-agent's `createAgentSession` hits at runtime beyond what Operations interfaces cover (specifically: JSONL session file writes, `proper-lockfile` usage, settings persistence). The stub and Tauri bridge strategy must be confirmed before writing the Phase 4 plan. If `createAgentSession` is incompatible with browser+stubs in ways we can't bridge, the fallback is to keep using the bare `Agent` class for sessions (implementing session JSONL persistence ourselves over `fs_bridge`). This is the one known architectural risk that can't be resolved until Phase 4 begins.
