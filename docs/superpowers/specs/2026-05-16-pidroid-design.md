# PiDroid Design Spec

**Date:** 2026-05-16
**Status:** Approved (brainstorming complete)
**Scope:** Initial design for v1; identifies extension points for future work.

## 1. Project Overview

PiDroid is a mobile native UI for the [Pi coding agent](https://pi.dev). It runs the Pi agent on-device (no remote agent or bridge required, network access only for LLM providers) and provides a general-purpose terminal-inspired interface to it. Like Pi's TUI, PiDroid supports self-modification: the agent can write extensions that the app loads at runtime.

**v1 platform:** Android. The architecture is cross-platform from day one; iOS follows once core features are stable.

**Out of scope for v1:** background sessions, multi-device cloud sync, MCP support, plugin marketplace. Architecture leaves clean extension points for these.

## 2. Goals and Constraints

**Goals**
- Native UI for Pi on Android (iOS-capable architecture)
- Pi runs on-device; no network except LLM provider HTTPS
- Same WASM tool set works on Android and iOS (no platform-specific tool binaries)
- Terminal-inspired minimal UI (dark theme, monospace, dense info)
- Full Pi session model: multiple sessions, fork/clone/branch
- Full extension system, including agent-written hot-reloadable extensions
- All LLM providers pi-agent-core supports
- Security: defence in depth against prompt injection, the lethal trifecta, and untrusted extensions

**Constraints**
- Default working directory: app-private storage (sandboxed)
- User-picked directories and shared storage: v2
- iOS App Store sandbox rules (no shell subprocess spawning)

## 3. Framework and Stack

**Framework:** Tauri 2.x — Rust backend + system WebView frontend on Android and iOS.

**Frontend (JS/TS in WebView):** TypeScript, React 19 (for ecosystem fit with Streamdown / assistant-ui), Vite build, Tailwind or CSS modules for the terminal aesthetic. The full Pi stack comes from `@earendil-works/pi-coding-agent`: tools (via per-tool pluggable Operations interfaces), session management (`createAgentSession`, `SessionManager`), extension loading (`DefaultResourceLoader`), and the base `Agent` runtime from its peer dependency `@earendil-works/pi-agent-core`. pi-coding-agent is Node.js-only as published but is bundled via Vite with Node.js built-in stubs (`node:fs`, `node:child_process`, etc. mapped via `resolve.alias`). At runtime, Operations interfaces intercept all file I/O before any Node.js code paths execute; session/extension file I/O likewise routes through Tauri `fs_bridge` commands via our stubs or adapters.

**Backend (Rust in `src-tauri`):** Tauri commands for file system, credential storage, asset serving, and outbound HTTPS proxying. No agent logic.

**WASM runtime:** WebAssembly in the system WebView (V8 on Android, WebKit on iOS). WASI imports polyfilled by `@bjorn3/browser_wasi_shim`. No native WASM runtime in v1.

**LLM provider transport:** all outbound HTTPS routed through Rust for active-provider URL validation.

## 4. Architecture

Three layers with two clean interface boundaries.

```
+-----------------------------------------------------------------+
|  WebView (Android System WebView / WKWebView on iOS)            |
|                                                                 |
|  +--------------------------+   +---------------------------+   |
|  | Main thread - UI         |   | Web Worker - Agent        |   |
|  |                          |   |                           |   |
|  | * Terminal-inspired chat |   | * pi-agent-core           |   |
|  | * Streamdown (markdown)  |   | * ExecutionEnv adapter    |   |
|  | * Session list/switcher  |   | * BashToolEnv (WASM bundle|   |
|  | * Settings UI            |   |   compiled + cached)      |   |
|  | * Extension UI handlers  |   | * AuthStorage adapter     |   |
|  | * Pi RPC client          |   | * Default extensions      |   |
|  +-----------+--------------+   | * Pi RPC server           |   |
|              |                  +---+-----------------------+   |
|              |  Pi RPC over         |                           |
|              |  MessageChannel      |                           |
|              +<---------------------+                           |
|                                     |                           |
|                                     +--+ Tool Worker Pool       |
|                                        | (4 reusable workers,   |
|                                        | each runs one WASM     |
|                                        | tool at a time)        |
+-----------------------------------------+-----------------------+
                                        |  Tauri IPC
                                        v
+-----------------------------------------------------------------+
|  Rust Backend (src-tauri)                                       |
|                                                                 |
|  * fs_bridge (sandboxed, approval-gated for sensitive paths)    |
|  * auth_storage (Tauri Stronghold, one-way bridge)              |
|  * asset_serving (bundled WASM tools)                           |
|  * llm_request (validated outbound HTTPS proxy)                 |
|  * approval_policy (in-memory per-session policy)               |
|  * platform_info                                                |
+-----------------------------------------------------------------+
                                  |  HTTPS to active provider only
                                  v
                          LLM provider (Anthropic, OpenAI, ...)
```

### Interface boundaries

**UI ↔ Agent**: Pi RPC over `MessageChannel`. Transport-agnostic — UI doesn't know the agent runs in a Worker. Could later move to a foreground-Service-hosted WebView without UI changes.

**Agent ↔ Platform**: Tauri commands. All side-effecting calls (file I/O, network, credential access, extension loading) go through Rust. Rust is the security boundary.

### Concurrency model

- **Agent Worker per session**. Switching sessions retargets the `MessageChannel`; no state mixing.
- **Tool Worker Pool** (4 workers, configurable). Compiled `WebAssembly.Module`s shared across workers via structured cloning. Workers are reused across invocations; reset between calls.
- **Subagent Workers** (v2): one Worker per active subagent, full pi-agent-core instance, speaks Pi RPC back to parent agent.

### Background-session readiness (v2)

Already supported architecturally because of the transport-agnostic Pi RPC boundary. v2 path:
- Move Agent Worker out of UI WebView, into a hidden WebView hosted by a Tauri Android plugin running as a foreground Service
- UI ↔ Agent transport becomes Tauri IPC instead of MessageChannel
- Session state persists in pi-agent-core's JSONL files; survives any process restart
- `PiRpcClient` designed for reconnection from day one
- iOS background support is fundamentally limited (App Store sandbox); v2 iOS will deliver local notifications when agent emits `agent_end`

## 5. Components

### 5.1 UI Layer (main thread)

**`App`** — shell, hosts Chat / Sessions / Settings top-level views, holds the `PiRpcClient`.

**`ChatView`** — primary surface. Composes `Header`, `MessageList`, `WorkingIndicator`, `WidgetSlot(above)`, `Editor`, `WidgetSlot(below)`, `Footer`. Subscribes to Pi RPC events.

**`Header`** — session name, model, thinking-level indicator. Title settable via extension `setTitle`.

**`MessageList`** — virtualised scroll. Dispatches each entry to the right renderer.

**`MessageRenderer`** — handles all Pi message types:
- `UserMessage` — markdown
- `AssistantMessage` — Streamdown (markdown + Shiki); abort/error stop reasons in error colour
- `ThinkingBlock` — collapsible, italic; respects `set_thinking_level` and global collapse toggle
- `ToolCallBlock` — status-coloured (pending/success/error); collapsible; honours custom `renderCall`/`renderResult`
- `BashExecutionBlock` — distinct bordered block for `!command`/`!!command`, streaming output, exit code
- `DiffBlock` — word-level intra-line diff highlighting
- `CompactionSummaryCard` — visual card when context is compacted
- `BranchSummaryCard` — visual card on `/tree` navigation off a branch
- `SkillInvocationMessage` — when a skill is invoked
- `CustomMessage` — extension-registered renderers (`pi.registerMessageRenderer`)
- Inline image attachments rendered as `<img>`

**`WorkingIndicator`** — animated spinner + working message; extensions can customise frames and text.

**`WidgetSlot`** (above + below editor) — renders extension widgets (`setWidget(key, lines, placement)`); sorted by key.

**`Editor`** — multi-line touch input with:
- `@filename` fuzzy file search
- `/` command palette (built-in + prompt templates + skills + extension autocomplete providers)
- `!command` / `!!command` bash-input prefixes (second hidden from model)
- Image paste, multi-line submit
- Editor border colour reflects thinking level
- `EditorAutocomplete` — extensions can stack providers via `addAutocompleteProvider`

**`Footer`** — Pi's signature status line (mobile-adapted):
- Line 1: working dir + git branch + session name
- Line 2: token usage, cost, context %, model, thinking level
- Line 3 (optional): extension status entries (sorted by key)
- Context % colour-coded (yellow >70%, red >90%); `(sub)` for OAuth subscription; `(auto)` for auto-compaction

**`SessionList`** (top-level view) — fuzzy-searchable list + tree view. Filter modes: default / no-tools / user-only / labeled-only / all. Long-press for fork / clone / rename / delete / branch-summary actions.

**`Settings`** (top-level view) — provider API keys (via `get_available_models`), default model, thinking level, message-delivery modes, auto-compaction toggle, theme picker, working directory (v2), installed extensions list with provenance and approval state.

**`ExtensionUIHost`** — renders all `extension_ui_request` events as native UI:
- `select` → bottom sheet (timeout support)
- `confirm` → alert dialog (timeout, AbortSignal)
- `input` → text prompt sheet
- `editor` → full-screen monospace editor
- `notify` → toast
- `setStatus`, `setWidget`, `setTitle`, `setEditorText`, `setEditorComponent`, `setWorkingMessage`, `setFooter` → handled by corresponding UI components
- `request_platform_approval` (PiDroid-specific) → approval sheet for Rust-gated dangerous actions

**`ThemeProvider`** — colour-token-based theme (matches Pi's ~50-token contract). Hot-swappable on `/reload`.

**`OAuthFlow`** — Tauri WebView plugin window for OAuth redirect, isolated from the agent's main WebView. CSP allows only the IdP domain.

**`PiRpcClient`** — only piece touching the worker boundary. Designed for reconnection from day one.

### 5.2 Agent Layer (Agent Worker)

**`PiRpcServer`** — full Pi RPC protocol surface. Translates RPC commands into pi-agent-core API calls; emits typed events back over the channel.

**`AgentSession`** — wraps `createAgentSession()` from `@earendil-works/pi-coding-agent`. Owns session lifecycle, message history, model selection, resource loader. pi-coding-agent's session management writes JSONL files for session persistence; our `fs_bridge` Tauri commands handle this I/O (Node.js fs stubs redirect to Tauri in the session layer).

**`ExecutionEnvAdapter`** — implements pi-coding-agent's per-tool Operations interfaces (`ReadOperations`, `EditOperations`, `WriteOperations`, `GrepOperations`, `FindOperations`, `LsOperations`, `BashOperations`). Each interface's methods delegate to Tauri `fs_bridge` commands (with Rust-side sandbox enforcement). `BashOperations.exec` delegates to `ToolPool`, which runs `wash` in a Tool Worker.

**`BashToolEnv`** — at Agent Worker startup, fetches bundled `.wasm` assets via Tauri and compiles each into a `WebAssembly.Module`. Held in memory, transferable to Tool Workers cheaply.

**`ToolPool`** — manages 4 Tool Workers. Exposes `run(toolName, args, env, stdin, cwd)` → `Promise<{stdout, stderr, exitCode}>` with `onChunk` streaming. Round-robin, queues when busy, recovers from worker crashes.

**`AuthStorageAdapter`** — implements pi-agent-core's `AuthStorage` interface. One-way bridge: pi-agent-core can use credentials for HTTPS calls (via Rust-proxied `llm_request`); raw credentials never appear in JS-accessible state or extension code.

**`ResourceLoaderAdapter`** — implements pi-agent-core's `DefaultResourceLoader` using `ExecutionEnvAdapter`. Watches extension directories; triggers reload on `/reload`. Computes SHA-256 of each extension at load time; refuses to load unrecognised hashes (see Extension Approval below).

### 5.3 Tool Layer (Tool Workers)

**`ToolWorker`** — minimal worker. Receives `{module, args, env, stdin, cwd, preopens}`, sets up WASI instance via `@bjorn3/browser_wasi_shim`, `WebAssembly.instantiate(module, imports)`, calls `_start`. Streams stdout/stderr chunks back; posts final result.

**WASI filesystem adapter** — `PreopenDirectory` backed lazily by Tauri file ops (not slurped into memory). Wrapper around `@bjorn3/browser_wasi_shim`'s `File` and `Directory` that calls Tauri commands on demand.

### 5.4 Default Extensions (shipped with the app)

Regular Pi extensions, no special privileges, installed by default. UX layer over the Rust enforcement layer.

- **`permission-gate`** — intercepts `tool_call` events for `bash`, `write`, `edit`; prompts via `ctx.ui.confirm` with "Allow once / Always for session / Deny". Default-allows `read`, `grep`, `find`, `ls`. (Rust-side gates are the actual enforcement.)
- **`todo-write`** — registers a `todo_write` tool; `pi.registerMessageRenderer` for live checklist.
- **`web-fetch`** — `web_fetch` tool with per-domain allowlist and confirm for unfamiliar domains.
- **`web-search`** — `web_search` tool backed by a configurable provider (Exa/Tavily/etc.).
- **`mobile-defaults`** — sensible mobile settings (image attachments on, etc.).
- **`session-share`** — `/share` slash command, uploads session to configurable share endpoint.
- **`undo-redo`** — `/undo` and `/redo` checkpoint commands.

Each extension is well under 200 lines of TypeScript. Sources live at `src/extensions-default/` and are bundled into the app's read-only resource bundle (extracted to `{app_resources}/system-extensions/` at install time). `ResourceLoaderAdapter` loads from both `{app_resources}/system-extensions/` (read-only, ships with the app) and `{app_data}/extensions/` (user-writable, where agent-written extensions land). System extensions have pre-populated approval ledger entries (signed at build time) so they load without prompting on first run.

### 5.5 Platform Layer (Rust, `src-tauri`)

- **`fs_bridge`** — `read_file`, `write_file`, `mkdir`, `readdir`, `stat`, `remove`, `exists`, `realpath`. All paths validated against sandbox root. Path traversal and symlink escapes rejected. Sensitive paths (extension dir, settings, auth) require approval-policy match.
- **`auth_storage`** — wraps Tauri Stronghold for `get_credential`, `set_credential`, `list_providers`. Encrypted at rest. Read access only by `llm_request`; not exposed to general JS.
- **`asset_serving`** — bundled WASM tool `.wasm` files exposed via Tauri resource API.
- **`llm_request`** — outbound HTTPS proxy. Validates URL against active provider config. Returns streaming response back to JS. Only path through which the WebView can reach the network.
- **`approval_policy`** — in-memory per-session policy. `request_approval(action, scope)`, `grant_approval(token, scope)`, `revoke_approval`. Persisted per session.
- **`platform_info`** — OS, version, app data dir path.

## 6. Pi RPC Protocol

The interface between UI and Agent. Identical to Pi's documented RPC mode (`pi --mode rpc`), so the Agent layer could later be relocated to an external Pi process without UI changes.

**Commands the UI sends:**
- Prompting: `prompt`, `steer`, `follow_up`, `abort`
- State: `get_state`, `get_messages`, `get_session_stats`
- Models: `set_model`, `cycle_model`, `get_available_models`, `set_thinking_level`, `cycle_thinking_level`
- Queue: `set_steering_mode`, `set_follow_up_mode`
- Context/sessions: `compact`, `set_auto_compaction`, `new_session`, `switch_session`, `fork`, `clone`, `set_session_name`, `export_html`
- Execution: `bash`, `abort_bash`, `get_commands`
- Retry: `set_auto_retry`, `abort_retry`
- Extension UI: `extension_ui_response`

**Events the Agent emits:**
- Lifecycle: `session_start`, `session_end`, `agent_start`, `agent_end`, `turn_start`, `turn_end`
- Messages: `message_start`, `message_update` (with `assistantMessageEvent`: `text_*`, `thinking_*`, `toolcall_*`, `done`, `error`), `message_end`
- Tools: `tool_execution_start`, `tool_execution_update`, `tool_execution_end`
- System: `queue_update`, `compaction_start`, `compaction_end`, `auto_retry_start`, `auto_retry_end`, `extension_error`
- Extension UI: `extension_ui_request` (methods: `select`, `confirm`, `input`, `editor`, `notify`, `setStatus`, `setWidget`, `setTitle`, `set_editor_text`, plus PiDroid additions: `request_platform_approval`, `open_url`)

## 7. Extension System

Extensions are TypeScript files loaded by `ResourceLoaderAdapter` at session start or on `/reload`. They use the full pi-agent-core extension API.

### 7.1 Extension primitives (v1 must support all)

**Registration:**
- `pi.registerTool({...})` — with `renderCall`, `renderResult`, `onUpdate`, `renderShell: "default"|"self"`
- `pi.registerCommand({...})` — slash commands with arg-completion callbacks
- `pi.registerMessageRenderer(type, renderer)` — custom message types
- `pi.registerShortcut({...})` — keyboard shortcuts (relevant for external keyboards)
- `pi.registerFlag({...})` — accepted, surfaced via deep-link params in v2
- `pi.registerProvider({...})` / `pi.unregisterProvider(name)` — dynamic LLM provider registration
- Built-in tool override: extensions can shadow any of `read`, `bash`, `edit`, `write`, `grep`, `find`, `ls`

**Event subscriptions (`pi.on(event, handler)`):**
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

**Shared bus:** `pi.events` — extensions communicate with each other.

**Imperative APIs:**
- `pi.sendMessage(...)` (with `display: false` to hide), `pi.sendUserMessage(...)`
- `pi.exec(command)` (routes through `ExecutionEnvAdapter.Shell`)
- `pi.appendEntry(customType, data)` (persist extension state)
- `pi.setSessionName`, `pi.setLabel`, `pi.setModel`, `pi.setThinkingLevel`
- `pi.setAutoCompaction`, `pi.setSteeringMode`, `pi.setFollowUpMode`, `pi.setAutoRetry`

**Context APIs (`ctx.*`):**
- `ctx.reload()` (in `ExtensionCommandContext`) — full reload of extensions/skills/prompts/themes
- `ctx.ui.*` — full UI surface (see Section 5.1 `ExtensionUIHost` for the supported methods)

### 7.2 Not supported on mobile

- Terminal-specific UI (OSC 133/8, Kitty/iTerm2 image protocols, terminal title)
- External editor via `$VISUAL`/`$EDITOR` — replaced by full-screen editor view
- Hardware-cursor IME via `CURSOR_MARKER` APC escapes — native mobile IME used
- Differential terminal-rendering primitives

### 7.3 Extension approval

Every extension must be approved before loading:

- Each extension's content gets a SHA-256 hash recorded in `{app_data}/extensions/.approvals.json` (with file name, hash, approval timestamp, source: `agent_written` or `user_installed`, session that authored it)
- `ResourceLoaderAdapter` computes hash at load time; refuses to load on hash mismatch or unknown file
- Unapproved extension surfaces an approval sheet showing file name, source, and diff against previously-approved version (or full content if first approval)
- User taps Approve / Reject / Defer
- Bundled system extensions ship with a pre-populated ledger (signed at build time)
- Writes to `.approvals.json` are themselves a dangerous action gated at the Rust layer — no extension can self-approve

### 7.4 Self-modification cycle

The agent writes a new `.ts` file via the `write` tool (which goes through `ExecutionEnvAdapter` → Rust `fs_bridge` → approval-gated write into extensions dir → approval sheet → user approves). On `/reload`, `ResourceLoaderAdapter` discovers the new file, prompts for approval, loads it. Future turns see the new tool/command/handler.

## 8. WASM Tool Bundle

Loaded by `BashToolEnv` at Agent Worker startup. Mounted into `wash`'s `/bin/`.

- `wash.wasm` — minimal WASI shell (from `jswasi`)
- `coreutils.wasm` — uutils 0.8+ multicall (ls, cat, cp, mv, rm, mkdir, head, tail, sort, uniq, wc, cut, tr, basename, dirname, env, printf, ~70 utilities total)
- `findutils.wasm` — uutils find, xargs
- `diffutils.wasm` — uutils diff, cmp
- `ripgrep.wasm` — fast grep (when invoked from bash; Pi's native `grep` tool stays JS for simplicity)

Estimated bundle size: 10–15 MB compressed.

**Not included** (acknowledged gaps):
- `bash` — no production WASI build exists; `wash` covers shell-script semantics
- `sed`, `awk` — no maintained WASI builds; agent uses JS-side alternatives or `tr`/`cut`
- `git` — `gitoxide` compilation to WASI in progress; v2 candidate
- `node`, `npm`, `python` — not in scope for v1

## 9. Tool Architecture

Pi ships 7 built-in tools: `read`, `bash`, `edit`, `write`, `grep`, `find`, `ls`.

- **`read`, `write`, `edit`, `grep`, `find`, `ls`** — provided by `@earendil-works/pi-coding-agent` via factory functions (`createReadTool`, `createEditTool`, etc., or `createCodingTools` for all at once). Each factory accepts a pluggable Operations interface (`ReadOperations`, `EditOperations`, etc.) that we implement against Tauri `fs_bridge` commands. This means pi-coding-agent's tool logic runs in the Agent Worker with our Tauri-backed I/O — no Node.js file system is used at runtime. **No WASM is involved in any of these.**
- **`bash`** — calls our `BashOperations.exec(command, cwd, options)` implementation, which delegates to `ToolPool`, which runs `wash` in a Tool Worker. `wash` parses the command and dispatches to bundled WASI tools at `/bin/`. Pipes, redirects, and env substitution handled by `wash`.

**Node.js bundling:** pi-coding-agent's source imports `node:fs`, `node:path`, `node:os`, `node:crypto`, `node:child_process`, etc. We stub these at build time via `vite.config.ts` `resolve.alias` entries. At runtime, none of the stubbed code paths execute because our Operations implementations intercept all I/O before reaching the Node.js defaults.

**Migration path:** `@earendil-works/pi-agent-core` is developing a cross-platform "harness" API (unreleased as of May 2026) that will eventually provide equivalent abstractions without requiring Node.js stubs. When it ships and pi-coding-agent migrates to it, our Operations adapter becomes the migration shim — swapping pi-coding-agent's tool factories for harness equivalents requires only updating `ExecutionEnvAdapter`, not the Tauri bridges or Rust backend.

`ToolPool` is therefore only used for `bash`. The other tools run in the Agent Worker's main JS thread (Tauri I/O is async, so they don't block).

## 10. Security

PiDroid is a coding agent with file access, shell execution, and LLM-driven behaviour. Security is a primary design concern, not a bolt-on.

### 10.1 Threat model

Defended against:
- Malicious file content attempting prompt injection
- Malicious tool result (web_fetch from hostile URL) attempting prompt injection
- Malicious user-installed extension
- Malicious agent-written extension
- Compromised LLM provider attempting data exfiltration
- The agent itself, having absorbed malicious instructions, attempting destructive actions

Accepted user responsibility:
- The user can explicitly broaden the agent's scope (writes to additional paths, web_fetch to additional domains); we make these explicit choices, not defaults

### 10.2 Security boundary: Rust, not JS

**JS-level gating (permission-gate extension) is for UX only — it presents nicely-worded prompts.** The actual enforcement is in the Rust backend. Every dangerous Tauri command checks the `approval_policy` state; if no matching approval, returns `Err(NeedsApproval)` which the JS surfaces as `request_platform_approval`. User taps Allow → UI calls `grant_approval(token)` → original command retries.

This defends against malicious extensions that try to bypass JS-side permission-gate (e.g., by registering an earlier `tool_call` handler, unregistering permission-gate, or calling Tauri commands directly).

### 10.3 Enumerated dangerous actions

All require Rust-side approval:
- File writes outside the session's working directory
- File writes or reads to/from sensitive paths: extensions dir (`{app_data}/extensions/`), approvals ledger (`{app_data}/extensions/.approvals.json`), settings (`{app_data}/settings.json`), session policy file, Stronghold storage
- Mutations to settings or permissions policy
- Adding, changing, or loading any extension
- Network requests outside the active LLM provider URL
- Storing new credentials
- Switching working directory scope (v2 feature)
- Any access to Stronghold

### 10.4 Approval scopes

For each approval request, the user chooses:
- Just this action
- Always for this session
- Always for this project

No permanent global approval for dangerous actions. Approvals persist in a per-session policy file inspectable and revocable from Settings.

### 10.5 Lethal trifecta defence

Simon Willison's framing: agents become dangerous when combining (a) private data access, (b) untrusted content, (c) exfiltration channel. We break each leg:

**Private data scope (narrow by default)**
- Working directory: app-private storage only (v1). Agent literally cannot reach user photos, documents, contacts.
- API keys: Tauri Stronghold, encrypted, password-protected. `AuthStorageAdapter` is a one-way bridge — credentials never appear in tool output or LLM context. Only the Rust `llm_request` command reads them; not exposed to JS or extensions.
- Session JSONL files: app-private; no auto-sync.

**Untrusted content (contained, not validated)**
- Files in the working directory are assumed untrusted
- Web content via `web_fetch` is untrusted; default policy asks for confirm on unfamiliar domains
- No content classifier (false security); instead, make *consequences* of acting on untrusted content visible and approval-gated

**Exfiltration channel (cut hardest)**
- WebView CSP: `connect-src 'none'`. The WebView has no direct network privilege.
- All outbound HTTPS routes through Rust `llm_request`, which validates URL against active provider config
- `web_fetch` extension: per-domain allowlist; no `*`; confirm on unfamiliar domains
- No `curl`, `wget`, `nc`, or other network tools in the WASM bundle (deliberately)
- `/share` extension: opt-in per session; never automatic
- No background phone-home

### 10.6 Self-written extension defences

When the agent writes a `.ts` file to `{app_data}/extensions/`:
- The write itself is a Rust-gated dangerous action — user must approve writing to extensions dir
- The extension is not auto-loaded; on next `/reload`, the approval sheet appears showing file contents and source attribution
- Once loaded, the extension runs with full extension API privileges, but is still constrained by:
  - Rust-side gates on every dangerous action it attempts
  - Cannot access credentials (AuthStorageAdapter is one-way)
  - Cannot reach arbitrary network endpoints (CSP + Rust validation)
  - Cannot escape file sandbox (fs_bridge validates paths)
  - `permission-gate` UX wrapper still fires for tool calls (replaceable, but fires by default)

### 10.7 WebView and process security

- **CSP**: `default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'none'; img-src 'self' data:; style-src 'self' 'unsafe-inline'`
- **No `addJavascriptInterface`** — Tauri uses `postMessage` IPC (type-safe, no reflection exposure)
- **Deep-link handling** — only `pidroid://oauth-callback` accepted
- **Updates** — only via official app stores; no in-app autoupdate of agent or app code

### 10.8 Resource limits

- Tool Worker memory: 256 MB cap; exceeding terminates the worker
- Tool Worker timeout: 5 min hard cap; killable from UI mid-execution
- WASM module loading: only from bundled assets path or extension-declared paths; no arbitrary URL loading
- Session storage: JSONL file soft-capped at 16 MB per session before mandatory compaction; auto-compaction triggers at 70% context window utilisation regardless of file size

### 10.9 Credential scrubbing

Session-write paths pattern-match-redact known credential formats (API key prefixes, OAuth bearer tokens, JWT shapes) before writing to JSONL. Defence in depth — credentials shouldn't appear there anyway, but pattern-match is the backstop.

### 10.10 Session log reads are not gated

Reading session logs and memory files (AGENTS.md, MEMORY.md, etc.) is core to Pi's normal operation. Gating these would make every turn unusable. The trust boundary is implicit: "everything the LLM sees, the LLM provider sees" — this is inherent to using an LLM. Defence is in controlling what *enters* these files (credential scrubbing) and what *leaves* the device (CSP, llm_request URL validation, web_fetch allowlist).

### 10.11 Open residual risk

- Clever extensions can still misbehave inside their sandbox (consume CPU, spam files in app storage, log everything). We don't fully sandbox extension misuse beyond the boundaries above.
- Prompt injection that convinces the user to tap "Allow" remains possible (social engineering). Confirm dialogs show actual command/path/URL plainly to mitigate, but this is fundamentally a human-judgement problem.
- iOS WebKit vulnerabilities would affect WASM isolation; we depend on Apple's patching.

## 11. Testing

**Layer 1: JS unit tests (Vitest)** — adapters, bridges, message renderers, default extensions, PiRpcClient/Server protocol round-trips.

**Layer 2: Rust unit tests (`cargo test`)** — fs_bridge sandbox validation (path traversal, symlink escapes), auth_storage encryption, asset_serving, approval_policy state.

**Layer 3: Pi RPC integration tests (Vitest with mock LLM)** — the critical layer. Spawn a real Agent Worker (Node.js env), inject mock LLM, drive Pi RPC interactions, assert event streams. Covers: prompt → response, tool calls, permission flow, fork/clone, hot-reload, compaction, crash recovery.

**Layer 4: WASM tool smoke tests** — each `.wasm` loads, instantiates, runs a sample invocation.

**Layer 5: UI integration tests (Playwright via Tauri WebDriver)** — end-to-end flows with mock LLM: cold launch → settings → chat → permission flow → tool result → session switch.

**Layer 6: Cross-platform smoke tests** — manual/scripted device runs on Android (and iOS when added).

**CI:** Layers 1–4 per commit, +5 per PR, +6 per release.

The **mock LLM provider** is the single most important test asset: makes the entire Pi RPC stack testable deterministically.

## 12. Repository Layout

```
pidroid/
├── src/                         # Web frontend (TypeScript + React)
│   ├── ui/                      # UI components (ChatView, Settings, etc.)
│   ├── agent/                   # Agent Worker entry + adapters
│   ├── tool-worker/             # Tool Worker entry
│   ├── extensions-default/      # Default Pi extensions (TS source, bundled)
│   ├── pi-rpc/                  # PiRpcClient / PiRpcServer
│   └── lib/                     # shared utilities
├── src-tauri/                   # Rust backend
│   ├── src/
│   │   ├── fs_bridge.rs
│   │   ├── auth_storage.rs
│   │   ├── asset_serving.rs
│   │   ├── llm_request.rs
│   │   ├── approval_policy.rs
│   │   └── platform_info.rs
│   ├── resources/
│   │   ├── wasm/                # Bundled .wasm tools (extracted at install)
│   │   └── system-extensions/   # Bundled default Pi extensions (built from src/extensions-default/)
│   └── Cargo.toml
├── tests/                       # Vitest integration tests
├── docs/superpowers/specs/      # This spec and future ones
└── package.json
```

## 13. Future Work (architecture-ready, out of scope for v1)

- **Background sessions** — move Agent Worker to Service-hosted hidden WebView; UI ↔ Agent transport becomes Tauri IPC; iOS limited by App Store sandbox
- **iOS target** — system WebView is WKWebView (WASM compatible); JS code unchanged; Rust uses Tauri's iOS plugin facilities; ShellInterpreter limitations on iOS (no subprocess) are moot because all tools are WASM
- **Subagents** — Worker per subagent, full pi-agent-core instance, speaks Pi RPC back to parent
- **MCP support** — JS shim translating MCP servers to Pi tools at session start (lazy-load to control context bloat)
- **User-picked working directory + shared storage** — abstraction in `fs_bridge` is in place; v2 adds scoped-storage backends per platform
- **Cloud session sync** — would require server infrastructure; out of scope
- **Push notifications when agent needs attention** — Android Service + iOS local notifications on `agent_end`
- **Themes ecosystem** — theme schema in place; v2 adds discovery/install UI
- **Hooks system** (PreToolUse, PostToolUse, Stop, SessionStart) — Pi extensions already subscribe to these events; v2 surfaces a non-code UI to wire them

## 14. Decisions Summary

| Decision | Choice | Reason |
|---|---|---|
| Framework | Tauri 2.x | JS-heavy architecture; Rust backend; cross-platform |
| Frontend | React + Streamdown + Shiki | Best AI-chat web ecosystem |
| Agent runtime | `pi-coding-agent` full stack (tools + sessions + extensions + resource loader) | Get Pi's full semantics without reimplementing; harness API migration in v3 |
| Base agent protocol | `pi-agent-core` (peer dep of pi-coding-agent) | Browser-compatible `Agent` class, event types, tool protocol |
| Tool implementations | `pi-coding-agent` via pluggable Operations interfaces | Get Pi's full tool semantics; migrate to harness API in v3 |
| Session management | `pi-coding-agent` `createAgentSession` / `SessionManager` | Full Pi session semantics (JSONL, fork/clone/branch) without reimplementing |
| Node.js stubs | Vite `resolve.alias` stubs for `node:fs` etc. | Operations interfaces intercept tool I/O; session I/O redirected through Tauri |
| UI ↔ Agent interface | Pi RPC over MessageChannel | Transport-agnostic; matches Pi's own spec |
| Tool execution | WASM tools via `@bjorn3/browser_wasi_shim` | Cross-platform; same code on Android and iOS |
| Tool worker model | Pool of 4 reusable workers | Parallel execution; cheap WASM instantiation per call |
| Default working directory | App-private storage | Narrow scope by default; explicit broadening later |
| LLM provider scope | All pi-agent-core supports | Configured at runtime via `get_available_models` |
| Session model | Full Pi (fork/clone/branch) | Match Pi's existing semantics |
| Extension system | Full Pi extension API | Including agent-written hot-reloadable |
| Security enforcement | Rust backend (not JS) | Defence in depth; extensions can't bypass |
| Network egress | All HTTPS through Rust `llm_request` | Active-provider URL validation; CSP `connect-src 'none'` |
| Extension approval | SHA-256 hash ledger, prompt on new or changed | Re-prompt on updates; agent-written get reviewed before load |
