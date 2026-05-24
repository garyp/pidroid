# Implementation Audit — 2026-05-21

## Summary

Phases 1 through 7 are substantially complete. Every planned phase has landed, with the phases-overview marking all of them done. The main gaps are in Phase 4's spec-promised feature set — specifically the full `ExtensionUIHost` method set (only 2 of 15+ methods implemented), the default extensions beyond `permission-gate` (6 of 7 unshipped), the extension approval ledger/SHA-256 flow (Rust hooks exist but the full UI/ledger is absent), and the full `ChatView` component set from the design spec (ThinkingBlock, ToolCallBlock, BashExecutionBlock, DiffBlock, Footer, etc. are absent from `MessageList`). Phase 6 Task 4 (real-device checklist doc) was silently dropped. Everything else either shipped as planned or was explicitly deferred with documented rationale.

---

## Per-plan / per-spec status

### Design spec: 2026-05-16-pidroid-design.md

- **DONE:** §3 framework (Tauri 2.x + React 19 + Vite), §4 architecture (two-process model, ToolPool, Pi RPC over MessageChannel), §5.2 agent layer (ExecutionEnvAdapter, BashToolEnv, ToolPool, AuthStorageAdapter), §5.3 tool layer (ToolWorker, WASI shim), §5.5 platform layer (fs_bridge, llm_request, approval_policy, asset_serving, platform_info; auth_storage fully covered by Stronghold), §6 Pi RPC protocol (full surface implemented), §8 WASM tool bundle (wash + coreutils + findutils + diffutils + ripgrep fetched via wasm:fetch), §9 tool architecture, §10.1–10.8 security model, §11 test layers 1–3, §12 repo layout
- **SKIPPED (intentional):** §13 future work — iOS target, background sessions (shipped!), subagents, MCP support, user-picked working directory, cloud sync, push notifications, themes ecosystem (loader infrastructure exists, theme picker absent), hooks system. Note: background sessions (§4) actually shipped in Phase 6 Task 5.
- **SKIPPED (unintentional):**
  - §5.1 full ChatView component set: `ThinkingBlock`, `ToolCallBlock`, `BashExecutionBlock`, `DiffBlock`, `CompactionSummaryCard`, `BranchSummaryCard`, `SkillInvocationMessage`, `WorkingIndicator`, `WidgetSlot`, `Header` (with model/thinking-level), `Footer` (token/cost/context%), inline image attachments. `MessageList` is still the Phase 1 skeleton rendering plain text. These are the "Phase 5: Full UI" deliverables that were never written.
  - §5.1 Editor advanced affordances: `@filename` fuzzy file search, `!command`/`!!command` bash-input prefixes, image paste, editor border colour reflecting thinking level, `EditorAutocomplete` with `addAutocompleteProvider`.
  - §5.4 default extensions: All shipped except `web-search` (intentionally removed — no credential storage path on `ExtensionAPI`). `todo` replaced `todo-write` to match upstream's action+details model.
  - §7.3 extension approval flow (full): SHA-256 ledger, approval sheet showing diff, pre-populated approval entries for system extensions. The `write_approvals` Rust approval scope exists (`pi-rpc-server.ts:857`) but the ledger, diff view, and system-extension pre-population are absent.
  - §5.1 `SessionList` advanced features: fuzzy search, filter modes (no-tools/user-only/labeled-only/all), branch-summary long-press action, clone action (fork exists, clone UI button exists, but no fuzzy search or filter modes).
  - §10.9 session JSONL credential scrubbing on write paths (assistant side is scrubbed in `pi-rpc-server.ts`; the session-file write path via `session-guards.ts` scrubs as well — this appears DONE, pending re-verification).
- **PARTIAL:**
  - §7.1 ExtensionUIHost: only `request_platform_approval` and `gate_tool_call` implemented (src/ui/ExtensionUIHost.tsx). The type comment at `src/pi-rpc/types.ts:252` explicitly calls out the missing methods: `select`, `confirm`, `input`, `editor`, `notify`, `setStatus`, `setWidget`, `setTitle`, `setEditorText`, `setEditorComponent`, `setWorkingMessage`, `setFooter`, `open_url`.
  - §11 testing layers: Layers 1–3 done, Layer 4 (WASM smoke) done, Layer 5 (WebDriver) removed — WebKitGTK automation mode silently blocks ES module execution regardless of protocol; not fixable at the application layer. Layer 6 (real-device smoke) manual-only with no checklist doc.

---

### Phase 1: Hello World

- **DONE:** All deliverables — Tauri scaffold, pi-agent-core Worker, Pi RPC types + client + server, mock LLM, minimal chat UI, integration tests, Android target. Tag `v0.1.0-phase1` exists per phases-overview.

---

### Phase 2: Real LLM + File Bridge

- **DONE (as corrected by 2.5):** fs_bridge Rust commands, auth_storage (initially plugin-store, corrected to Stronghold in 3a), tauri-plugin-http (replaced by llm_request in 3a), hand-rolled tools (replaced in 2.5), ExecutionEnvAdapter, Settings UI, tool execution events. All deviations were planned and corrected in subsequent phases.

---

### Phase 2.5: Replace Tools with pi-coding-agent

- **DONE:** pi-coding-agent installed, all Node.js stubs in `src/stubs/`, Vite alias map, ExecutionEnvAdapter rewritten with Operations interfaces, worker.ts updated, old tools.ts deleted.

---

### Phase 3a: Security

- **DONE:** Stronghold-encrypted credentials, approval_policy Rust module, fs_bridge dangerous-path enforcement, platform_info, llm_request streaming proxy, extension_ui_request/response Pi RPC plumbing (2 methods: `request_platform_approval` + `gate_tool_call`), ApprovalSheet, ExtensionUIHost dispatch skeleton, permission-gate extension, credential migration from plain JSON.
- **PARTIAL:** ExtensionUIHost wired for only 2 of 15+ planned methods (intentionally deferred to Phase 4c, which was never written as a separate plan).

---

### Phase 3b (original SAB plan): SUPERSEDED

- **SKIPPED (intentional):** Replaced by Phase 3b-JSPI plan. SharedArrayBuffer + Atomics approach disproved on Android WebView (no SAB). Decision documented in `docs/superpowers/decisions/`.

---

### Phase 3b (JSPI refresh): bash + ToolPool via JSPI

- **DONE:** BashToolEnv, ToolPool (4 workers), tool-worker/entry.ts, JSPI wrapping (wasi-fs-tauri.ts), asset_serving Rust command, tiny-exit.wasm fixture, bash/abort_bash/get_commands Pi RPC commands, permission-gate adds bash.

---

### Phase 3c: bash subprocess + syscalls

- **DONE:** Extended syscall dispatcher (wasi-ext-syscalls.ts), 22 WASI fs syscalls, subprocess spawning via main-thread spawn proxy, MemFS + Tauri-backed fs tiers, coreutils dispatch, pipe MemFS sharing, append redirect lazy-load, env builtin, fs_bridge dangerous-path → ERRNO_PERM, late-crash detection in worker-tauri-host.ts.
- **SKIPPED (intentional):** Concurrent pipes (documented as out-of-scope).

---

### Phase 4a: Sessions

- **DONE:** AgentSessionRuntime wired, OPFS-backed node:fs stubs, OPFS sync handle pool, SessionManager unmodified, credential scrubbing (session-guards.ts), fs_copy_in Rust command, full session/queue/retry/model Pi RPC surface, SessionList UI + Sessions tab, OPFS pruning sweep, Android + E2E coverage.

---

### Phase 4b: Sessions Polish

- **DONE:** OPFSSettingsStorage, persistent SettingsManager, credential_persist_failed event + CredentialFailureBanner, OPFSResourceLoader (replaces NullResourceLoader), assistant-side credential scrubbing (scrubDelta), get_current_settings RPC command, SettingsView model/thinking-level persistence.

---

### Phase 5: Extensions + Slash Commands + Session Tree

- **DONE:** Real extension loading in OPFSResourceLoader (loadExtensionFromFactory), get_commands from live extension runner + skills, slash command dropdown UI (SlashCommandDropdown.tsx), /bash + /help + /clear + /skill: + /extension command execution, session tree view (SessionTree.tsx, chevron collapse), resource-loading diagnostics (DiagnosticsView), multi-file skills + frontmatter validation + prompt arg substitution.
- **SKIPPED (intentional, documented in plan §5):** Per-extension worker isolation, extension approval ledger UI, full ExtensionUIHost method set, theme hot-swap/ThemeProvider, @filename file search, !command/!!command bash prefixes.

---

### Phase 6: Android Polish

- **DONE:** Performance baseline (docs/performance/baseline-2026-05.md), background sessions (Tasks 5a–5e all shipped: foreground service, hidden WebView, direct Rust IPC, reconnection logic, notification UX), deep-link handling (deep_link.rs, tao#1217 workaround), OAuth flow (Google + generic registry, PKCE, token refresh), performance polish (parallel WASM compile, worker_boot_breakdown event). Final verification commit `e38e3b0`. WebDriver tests (originally Task 1) removed — see §11 note.
- **SKIPPED (intentional):** iOS target. Message list virtualization (Task 2) intentionally skipped based on baseline data (0 dropped frames at 1000 messages).
- **SKIPPED (unintentional):** Task 4 — real-device smoke checklist doc (`docs/release/real-device-checklist.md`). No release directory exists, no checklist was created. The plan called for a written step-by-step manual protocol, and the performance baseline notes that real-device numbers are pending Task 4.

---

### Phase 7: CI + Releases

- **DONE:** ci.yml (fast suite on PR + push), android.yml (nightly + workflow_dispatch emulator suite), build-apk.yml (workflow_dispatch artifact + tag-triggered release), _fast-suite.yml (reusable), scripts/extract-version.sh, wasm:fetch CI caching. webdriver.yml removed — see §11 note above.

---

### T5 Background Sessions (5c/5d/5e sub-plan)

- **DONE:** All subtasks 5a–5e shipped (see Phase 6 Task 5 above). service_ipc.rs, service_lifecycle.rs, service-transport.ts, service-tauri-internals.ts, agent-only-entry.ts all exist.

---

## Highlights — unintentional skips

These are items the plan assumed would be done but were quietly dropped with no documented deferral.

1. **Full ChatView component set / "Phase 5: Full UI" (design spec §5.1)** — Severity: HIGH. The phases overview marks Phase 5 done but Phase 5 was scoped to extensions + slash commands + session tree, not the full UI described in the design spec. `MessageList` still renders plain text only (Phase 1 skeleton). Missing: `ThinkingBlock`, `ToolCallBlock`, `BashExecutionBlock`, `DiffBlock`, `CompactionSummaryCard`, `BranchSummaryCard`, `SkillInvocationMessage`, `WorkingIndicator`, `WidgetSlot`, full `Footer` (token/cost/context %), `Header` component, inline image rendering, `!command`/`!!command` Editor prefixes, `@filename` fuzzy search, `EditorAutocomplete`. Files: `src/ui/MessageList.tsx`, `src/ui/ChatView.tsx`, `src/ui/Editor.tsx`. The spec's "Phase 5: Full UI" section in the phases overview was planned but no phase plan document was ever written for it — the `2026-05-19-phase-5-extensions-slash-commands-and-tree.md` plan explicitly excludes most of these items.

2. **ExtensionUIHost full method set** — Severity: HIGH. `src/pi-rpc/types.ts:252` has a comment listing 13 unimplemented methods. Only `request_platform_approval` and `gate_tool_call` are handled. Phase 4c was noted as the place to complete this but no plan was written and no phase 4c exists. Extensions that call `ctx.ui.confirm()`, `ctx.ui.select()`, `ctx.ui.notify()`, `setWidget`, `setTitle`, etc. will silently receive an error response (`unsupported extension_ui method`).

3. **Default extensions — mostly shipped, web-search removed** — Severity: LOW (resolved). The design spec §5.4 listed 7 default extensions. All have now shipped except `web-search`, which was intentionally removed: it had no credential storage path on `ExtensionAPI` (agent had to pass an API key explicitly as a tool parameter), making it half-baked. `todo` was rebuilt on upstream's action+details model (`todo` tool replaces `todo_write`). Extensions shipped: `permission-gate`, `todo`, `web-fetch`, `mobile-defaults`, `session-share`, `undo-redo`.

4. **Extension approval ledger (full flow)** — Severity: MEDIUM. The Rust dangerous-path gate for `write_approvals` exists, but there is no SHA-256 ledger at `{app_data}/extensions/.approvals.json`, no approval sheet showing diffs, no pre-populated entries for system extensions, and no installed-extensions Settings view. Extensions load without any hash-based approval step. Noted as deferred in Phase 5 plan but not scheduled.

5. **Task 4 real-device smoke checklist** — Severity: LOW. `docs/release/real-device-checklist.md` was never created. The performance baseline notes that real-device data "should be added once Task 4's checklist is executed." No blocker to shipping but a gap in the release process.

---

## Highlights — partials worth following up

1. **ExtensionUIHost method set** (13 missing methods) — The dispatch table pattern is already in place (`src/ui/ExtensionUIHost.tsx`). Each additional method is an incremental switch case + a React component. Worth prioritizing because any extension that uses `confirm`, `select`, `notify`, or `setTitle` is silently broken today. High ROI for relatively small effort.

2. **Full ChatView / Message rendering** — Missing renderers (`ThinkingBlock`, `ToolCallBlock`, etc.) mean the UI doesn't display thinking blocks, tool calls, or bash output distinctly — they all appear as plain assistant text or not at all. This is a significant UX gap for a coding agent. Needs a dedicated "Phase 5: Full UI" planning pass.

3. **Extension approval ledger** — The Rust dangerous-path gate already fires on writes to the extensions dir. The missing piece is the JS-side ledger, diff view, and Settings tab for managing installed extensions. Medium effort but important for the self-modification security story. Phase 4c could be written as a short plan.

---

*Total items checked: ~60 across 14 plan files + 1 design spec.*
*Unintentional skips found: 5 (top 3 above). Partials worth following up: 3.*
