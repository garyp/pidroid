# PiDroid Phase 4a: Sessions — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Wire pi-coding-agent's `AgentSessionRuntime` into the agent worker, backed by OPFS-synced `node:fs` stubs, so that full session lifecycle (create, switch, fork, clone, rename, compact, export, delete) and queue/retry/model commands work end-to-end. After this phase the app has durable sessions, credential scrubbing, and a SessionList UI matching pi-coding-agent's native feature set.

**Architecture (Architecture B — see `decisions/2026-05-17-storage-architecture.md`):**
- Sessions live in **OPFS**, accessed via `FileSystemSyncAccessHandle` in the agent worker.
- `SessionManager` (from pi-coding-agent) is used **unmodified** — its synchronous `node:fs` calls are satisfied by our Vite stub which routes to OPFS sync handles.
- Everything else — extensions, agent project files, settings, credentials — stays in **Tauri `app_data_dir`** via `fs_bridge`.
- Phase 3a's full security infrastructure (`approval_policy`, `fs_bridge` dangerous-path enforcement, Stronghold, `extension_ui_request/response`, `permission-gate`) is preserved **unchanged**.

**Tech Stack:** Vitest (JS tests), `cargo test` (Rust tests), TypeScript, React, Tauri 2.x, OPFS `FileSystemSyncAccessHandle`, pi-coding-agent's `AgentSessionRuntime` + `createAgentSessionFromServices`.

**Out of scope (Phase 4b):** `ResourceLoaderAdapter`, all extension system work (extension approval flow, `ExtensionUIHost` full implementation, default extensions beyond `permission-gate`, `pi.registerTool/Command/MessageRenderer/Shortcut/Flag/Provider`, `WidgetSlot`, skills/prompt infrastructure). Also out of scope: bash (Phase 3b/5), OPFS pruning sweep (Phase 5).

---

## File structure

```
pidroid/
├── vite.config.ts                                     # MODIFY: remove pi-coding-agent alias; add new stub aliases
├── src/
│   ├── App.tsx                                        # MODIFY: add sessions tab
│   ├── agent/
│   │   ├── opfs-fs-root.ts                            # NEW: OPFS root accessor + sync handle pool
│   │   ├── null-resource-loader.ts                    # NEW: placeholder ResourceLoader for Phase 4b
│   │   ├── stronghold-auth-storage.ts                 # NEW: AuthStorage adapter wrapping src/lib/auth.ts
│   │   ├── session-guards.ts                          # NEW: credential scrubbing + 16MB size-cap wrappers
│   │   ├── worker.ts                                  # MODIFY: use AgentSessionRuntime; navigator.storage.persist()
│   │   └── pi-rpc-server.ts                           # MODIFY: wire AgentSessionRuntime; handle new commands
│   ├── pi-rpc/
│   │   ├── types.ts                                   # MODIFY: add session/queue/retry/model commands + events
│   │   └── client.ts                                  # MODIFY: sendWithResult + typed helpers
│   ├── stubs/
│   │   └── node-fs.ts                                 # REWRITE: OPFS-backed sync fs methods
│   ├── lib/
│   │   └── scrub-credentials.ts                       # NEW: credential pattern redaction
│   └── ui/
│       ├── SessionList.tsx                            # NEW: flat session list with long-press actions
│       ├── SessionsView.tsx                           # NEW: sessions tab container
│       └── ChatView.tsx                               # MODIFY: subscribe to session events; render name/queue/compaction
└── src-tauri/
    └── src/
        ├── fs_bridge.rs                               # MODIFY: add fs_copy_in command
        └── lib.rs                                     # MODIFY: register fs_copy_in
tests/
├── opfs-fs-root.test.ts                               # NEW: module guard + vitest env test
├── node-fs-opfs.test.ts                               # NEW: OPFS-backed fs method coverage
├── stronghold-auth-storage.test.ts                    # NEW: AuthStorage adapter (mock Stronghold)
├── scrub-credentials.test.ts                          # NEW: each pattern + innocent text unchanged
├── session-guards.test.ts                             # NEW: scrubbing + size-cap monkey-patch
├── pi-rpc-types.test.ts                               # NEW: result roundtrip / type check
├── pi-rpc-sessions.test.ts                            # NEW: session lifecycle commands (in-memory channel)
└── pi-rpc-queue.test.ts                               # NEW: queue/retry/model commands (in-memory channel)
```

**Unchanged from Phase 3a:** `src/lib/auth.ts`, `src/agent/llm-fetch.ts`, `src/extensions-default/`, `src/ui/ApprovalSheet.tsx`, `src/ui/ExtensionUIHost.tsx`, `src-tauri/src/approval_policy.rs`, `src-tauri/src/fs_bridge.rs` (except new command in Task 10), all six existing `fs_bridge` core functions' logic.

---

## Task 1: OPFS root accessor + sync handle pool

**Files:**
- Create: `src/agent/opfs-fs-root.ts`
- Create: `tests/opfs-fs-root.test.ts`

This module resolves the OPFS root once and provides a pool of open `FileSystemSyncAccessHandle`s so that repeated reads/writes to the same file reuse the handle (opening and closing handles is expensive; a pool avoids per-call overhead while satisfying the one-writable-handle-per-file constraint).

- [ ] **Step 1: Worker guard**

  At the top of `opfs-fs-root.ts`, detect whether we're running in a vitest Node environment (where `navigator` is absent). In that case, export throwing stubs for all public APIs so vitest imports the module without crashing:

  ```ts
  if (typeof navigator === "undefined" || typeof navigator.storage?.getDirectory !== "function") {
    // Vitest Node environment — export stubs that throw "OPFS not available"
    export const getOPFSRoot = () => { throw new Error("OPFS not available in this environment"); };
    // ... etc
  }
  ```

  Use a conditional module pattern (e.g., an `isOpfsEnv` boolean guard, not top-level `await` in the stub branch).

- [ ] **Step 2: Resolve OPFS root**

  In the real (worker) branch, store the root via a module-level promise resolved once:

  ```ts
  const rootPromise: Promise<FileSystemDirectoryHandle> = navigator.storage.getDirectory();
  export async function getOPFSRoot(): Promise<FileSystemDirectoryHandle> {
    return rootPromise;
  }
  ```

  Do NOT use top-level `await` here — Vite's worker bundling treats top-level `await` inconsistently across browsers; an explicit promise is safer.

- [ ] **Step 3: Path walker**

  Export `async function resolveDir(parts: string[]): Promise<FileSystemDirectoryHandle>` that:
  1. Calls `getOPFSRoot()`
  2. Walks `parts` calling `handle.getDirectoryHandle(part, { create: true })` for each segment
  3. Returns the leaf directory handle

  Export `async function resolveFile(parts: string[], create: boolean): Promise<FileSystemFileHandle>` that:
  1. Calls `resolveDir(parts.slice(0, -1))`
  2. Calls `dir.getFileHandle(parts[parts.length - 1], { create })` and returns it

- [ ] **Step 4: Sync handle pool**

  Export a module-level `Map<string, FileSystemSyncAccessHandle>` called `syncHandlePool`.

  Export `async function getSyncHandle(parts: string[]): Promise<FileSystemSyncAccessHandle>` that:
  1. Computes a canonical key `parts.join("/")` 
  2. Returns the cached handle if present and not closed
  3. Otherwise calls `resolveFile(parts, true)` then `fileHandle.createSyncAccessHandle()`, stores in pool, returns it

  Export `function closeAllPooledHandles(): void` that iterates the pool, calls `handle.close()` on each (catching errors), and clears the map.

  Export `function evictHandle(key: string): void` for single-entry eviction (used when a file is deleted).

- [ ] **Step 5: Tests**

  In `tests/opfs-fs-root.test.ts`:
  - Test that in vitest's Node environment (no `navigator`), importing the module does not throw and calling `getOPFSRoot()` throws with message "OPFS not available in this environment"
  - (If vitest's jsdom or happy-dom provides a mock `navigator.storage`, add a round-trip test using the mock)

  Run: `npm test -- tests/opfs-fs-root.test.ts` — must pass.

---

## Task 2: OPFS-backed `node:fs` stub

**Files:**
- Rewrite: `src/stubs/node-fs.ts`
- Create: `tests/node-fs-opfs.test.ts`

Replace the previous throwing/pass-through stub with a full OPFS-backed synchronous implementation. This is the mechanism by which `SessionManager` (from pi-coding-agent) writes JSONL files durably without any code changes to `SessionManager` itself.

- [ ] **Step 1: Read the current stub**

  Read `src/stubs/node-fs.ts` fully before editing. Note which methods already exist and which throw. Preserve the module's export shape (default export or named exports — match existing convention).

- [ ] **Step 2: Path translation helper**

  Add `function pathParts(p: string): string[]` that:
  1. Strips a leading `/` if present
  2. Splits on `/`
  3. Filters empty segments
  Returns a `string[]` suitable for `resolveDir` / `resolveFile` from Task 1.

  This is the OPFS analog of the `tauriPath()` helper used in the Phase 2.5 Operations adapter.

- [ ] **Step 3: Implement sync methods**

  Implement these methods, all synchronous (using `FileSystemSyncAccessHandle` read/write/flush):

  - **`readFileSync(path, options?)`** — open sync handle (via pool), `handle.getSize()`, allocate buffer, `handle.read(buffer, {at: 0})`, return `Buffer` or string (per options encoding)
  - **`writeFileSync(path, data, options?)`** — open sync handle, `handle.truncate(0)`, encode data to `Uint8Array`, `handle.write(buf, {at: 0})`, `handle.flush()`
  - **`appendFileSync(path, data, options?)`** — open sync handle, `handle.getSize()` to get current end offset, `handle.write(buf, {at: offset})`, `handle.flush()`
  - **`existsSync(path)`** — attempt `resolveFile(parts, false)` (with `create: false`); catch `NotFoundError` → return `false`; any success → return `true`. Because OPFS file handle resolution is async, run via a synchronous polyfill pattern: use a pre-initialized root + synchronous directory traversal. Note: OPFS directory traversal (`getDirectoryHandle`) is async, which conflicts with `existsSync` being synchronous. Resolution: maintain an in-memory shadow directory tree (a nested `Map`) that is updated on every `mkdirSync`/`writeFileSync`/`unlinkSync`/`rmSync` call. `existsSync` consults this in-memory tree only. Cold start: the shadow tree starts empty; files created before the worker loaded won't be seen until the session is reopened (acceptable — sessions are created fresh each worker start).
  - **`mkdirSync(path, options?)`** — `resolveDir(parts)` (with `{ create: true }` for each segment, already the default behavior); update shadow tree. If `options.recursive` is false and parent doesn't exist in shadow tree, throw `ENOENT`.
  - **`unlinkSync(path)`** — `resolveDir(parent).removeEntry(filename)`; evict from sync handle pool; remove from shadow tree.
  - **`rmSync(path, options?)`** — if `options.recursive`, call `resolveDir(parent).removeEntry(dirname, {recursive: true})`; else `unlinkSync(path)`.
  - **`readdirSync(path, options?)`** — use `for await (const [name] of dirHandle.entries())` collected into an array. Because the method must be synchronous but OPFS is async, this is a known limitation: `readdirSync` must use a synchronous workaround. Resolution: maintain shadow directory entries in the in-memory tree (populated on `mkdirSync`/`writeFileSync`); `readdirSync` returns the shadow tree entries for the path. Limitation documented in §self-review.
  - **`statSync(path)`** — returns `{ size: number, mtime: null, isFile(): boolean, isDirectory(): boolean }`. Size: if in shadow tree as file, open sync handle and call `handle.getSize()`. If directory, return size 0.
  - **`realpathSync(path)`** — identity function; return `path` unchanged.

  Methods not on this list should throw `new Error("node:fs <method> not supported in OPFS stub")` — same "fail fast" behavior as the previous stub.

- [ ] **Step 4: Async bootstrap for shadow tree**

  Export `async function initOPFSStub(): Promise<void>` that does a best-effort async scan of the OPFS root to pre-populate the shadow tree for any files that persisted from a previous session. This must be called by `worker.ts` (Task 9) before instantiating `AgentSessionRuntime`. If OPFS is unavailable (Node/vitest env), this function is a no-op.

- [ ] **Step 5: Tests**

  In `tests/node-fs-opfs.test.ts`, using vitest's `happy-dom` environment (or a custom in-memory OPFS mock):
  - `writeFileSync` then `readFileSync` roundtrips the data
  - `appendFileSync` appends to existing content
  - `existsSync` returns false for missing, true after write
  - `mkdirSync` creates a directory visible in shadow tree
  - `unlinkSync` removes file; `existsSync` returns false after
  - `statSync` reports correct size after write
  - `readdirSync` returns entries from shadow tree
  - `realpathSync` is identity
  - Unsupported method throws with clear message

  Run: `npm test -- tests/node-fs-opfs.test.ts` — must pass.

---

## Task 3: Remove the Vite alias for pi-coding-agent

**Files:**
- Modify: `vite.config.ts`

The current `vite.config.ts` has a specific alias pointing `@earendil-works/pi-coding-agent` directly at the `dist/core/tools/index.js` entry point. This was a workaround to avoid bundling the full package. Phase 4a needs `AgentSessionRuntime`, `createAgentSessionFromServices`, `SessionManager`, `AuthStorage`, `ModelRegistry`, `SettingsManager`, `ResourceLoader`, and related types — all of which require the full package entry point. Remove the alias and handle any new transitive stub requirements.

- [ ] **Step 1: Remove the alias**

  In `vite.config.ts`, remove:
  ```ts
  "@earendil-works/pi-coding-agent": resolve(__dirname, "node_modules/@earendil-works/pi-coding-agent/dist/core/tools/index.js")
  ```

- [ ] **Step 2: Identify new missing modules**

  Run `npm run build 2>&1 | grep "Could not resolve\|Cannot find module\|Failed to resolve"` to enumerate every module that now fails to resolve. Expect candidates: `jiti/static`, `typebox/compile`, `typebox/value`, `@earendil-works/pi-ai/oauth`, possibly others depending on what the extension loader chain imports.

- [ ] **Step 3: Add stub aliases**

  For each missing module identified in Step 2, add a Vite alias pointing to a stub file in `src/stubs/`. Where a stub file already exists and can be extended, extend it. Where a new stub is needed, create a minimal file that exports the symbols the bundler requires (verify by re-running the build after each addition).

  Pattern to follow: existing stubs in `src/stubs/` (e.g., `node-path.ts`, `node-os.ts`) export throwing no-ops for every named export the package expects.

- [ ] **Step 4: Verify**

  `npm run build` succeeds with zero unresolved-module errors.
  `npm test` passes (all existing tests green).

---

## Task 4: Stronghold `AuthStorage` adapter

**Files:**
- Create: `src/agent/stronghold-auth-storage.ts`
- Create: `tests/stronghold-auth-storage.test.ts`

`AgentSessionRuntime` (via `createAgentSessionFromServices`) accepts an `authStorage` argument typed as pi-coding-agent's `AuthStorage` interface. Phase 3a's `src/lib/auth.ts` exposes `getCredential`, `setCredential`, `deleteCredential`, `listProviders` backed by Tauri Stronghold. This task wraps those in the `AuthStorage` interface.

- [ ] **Step 1: Read `AuthStorage` interface**

  Locate the `AuthStorage` interface in `node_modules/@earendil-works/pi-coding-agent/`. Look in `dist/` for `AuthStorage` type definition. Note the exact method signatures: likely `get(provider: string): Promise<string | null>`, `set(provider: string, key: string): Promise<void>`, `remove(provider: string): Promise<void>`, `list(): Promise<string[]>`.

  If the interface has additional methods (e.g., `refreshCachedProviders`), stub them as no-ops returning the appropriate empty value.

- [ ] **Step 2: Implement adapter**

  Create `src/agent/stronghold-auth-storage.ts`:

  ```ts
  import { getCredential, setCredential, deleteCredential, listProviders } from "../lib/auth";
  import type { AuthStorage } from "@earendil-works/pi-coding-agent";

  export class StrongholdAuthStorage implements AuthStorage {
    async get(provider: string): Promise<string | null> {
      return getCredential(provider);
    }
    async set(provider: string, key: string): Promise<void> {
      return setCredential(provider, key);
    }
    async remove(provider: string): Promise<void> {
      return deleteCredential(provider);
    }
    async list(): Promise<string[]> {
      return listProviders();
    }
    // Add any additional AuthStorage methods here as no-ops if needed
  }
  ```

- [ ] **Step 3: Tests**

  In `tests/stronghold-auth-storage.test.ts`, mock `@tauri-apps/plugin-stronghold` the same way as `tests/auth-migration.test.ts`. Verify:
  - `get` returns `null` for unknown provider, value after `set`
  - `set` stores a value retrievable via `get`
  - `remove` makes `get` return `null` again
  - `list` returns providers that have been `set`

  Run: `npm test -- tests/stronghold-auth-storage.test.ts` — must pass.

---

## Task 5: Credential scrubbing helper

**Files:**
- Create: `src/lib/scrub-credentials.ts`
- Create: `tests/scrub-credentials.test.ts`

Implements §10.9 credential scrubbing: pattern-match-redact known credential formats before they reach the OPFS-backed session JSONL. This is a pure string-transform module with no I/O dependencies.

- [ ] **Step 1: Define patterns**

  The patterns to scrub (replace with `[REDACTED]`):

  | Name | Pattern |
  |---|---|
  | Anthropic API key | `sk-ant-[A-Za-z0-9_-]{20,}` |
  | OpenAI API key | `\bsk-[A-Za-z0-9]{20,}\b` (exclude `sk-ant-` via negative lookahead) |
  | OpenAI project key | `sk-proj-[A-Za-z0-9_-]{20,}` |
  | Bearer token | `Bearer\s+[A-Za-z0-9._-]{20,}` |
  | JWT | `\beyJ[A-Za-z0-9._-]{20,}\.[A-Za-z0-9._-]{20,}\.[A-Za-z0-9._-]+` |
  | Google API key | `\bAIza[A-Za-z0-9_-]{35}\b` |

  Apply patterns in order from most-specific to least-specific (Anthropic before OpenAI, OpenAI project before plain OpenAI) to avoid double-redaction artifacts.

- [ ] **Step 2: Implement exports**

  ```ts
  export function scrubCredentials(text: string): string;
  export function scrubContentArray<T extends { type: string; text?: string }>(
    items: T[]
  ): T[];
  ```

  `scrubContentArray` only modifies items with `type === "text"` — it passes other item types through unchanged (images, tool calls, etc.).

- [ ] **Step 3: Tests**

  In `tests/scrub-credentials.test.ts`:
  - One test per pattern verifying the pattern is redacted
  - One test verifying text with no credentials is returned unchanged (the function is not lossy on innocent content)
  - One test for `scrubContentArray` verifying non-text items are passed through
  - One test verifying multiple patterns in the same string are all redacted

  Run: `npm test -- tests/scrub-credentials.test.ts` — must pass.

---

## Task 6: Session guards (scrubbing + 16 MB size cap)

**Files:**
- Create: `src/agent/session-guards.ts`
- Create: `tests/session-guards.test.ts`

Wraps an `AgentSession` to intercept outgoing messages, scrub credentials before they are written to the session JSONL, and enforce the 16 MB JSONL soft-cap by triggering compaction when needed.

- [ ] **Step 1: Understand AgentSession interface**

  Locate `AgentSession` in `node_modules/@earendil-works/pi-coding-agent/`. Note the methods that accept user-supplied text that could contain credentials: likely `prompt`, `steer`, `followUp`, `sendUserMessage` (verify exact names in the dist). Also note the `compact(reason: string): Promise<void>` method and `sessionFile: string` property (or equivalent file-path accessor).

- [ ] **Step 2: Implement `applySessionGuards`**

  ```ts
  const GUARDED_FLAG = "__pidroidGuarded";
  const SIZE_CAP_BYTES = 16 * 1024 * 1024;

  export function applySessionGuards(session: AgentSession): AgentSession {
    if ((session as any)[GUARDED_FLAG]) return session; // idempotent

    const methodsToScrub = ["prompt", "steer", "followUp", "sendUserMessage"] as const;
    for (const method of methodsToScrub) {
      if (typeof (session as any)[method] !== "function") continue;
      const original = (session as any)[method].bind(session);
      (session as any)[method] = async (text: string, ...rest: unknown[]) => {
        await maybeCompact(session);
        return original(scrubCredentials(text), ...rest);
      };
    }

    (session as any)[GUARDED_FLAG] = true;
    return session;
  }
  ```

  `maybeCompact`: reads `statSync(session.sessionFile).size` from the OPFS-backed `node:fs` stub; if `>= SIZE_CAP_BYTES`, calls `await session.compact("auto:size_cap")`. Wrap in try/catch — if stat fails (file doesn't exist yet), skip compaction.

- [ ] **Step 3: Tests**

  In `tests/session-guards.test.ts`:
  - Verify that a credential pattern in a `prompt` call is redacted before the underlying method sees it
  - Verify `applySessionGuards` is idempotent (calling it twice doesn't double-wrap)
  - Verify `compact` is called when the mocked `statSync` returns a size >= 16 MB
  - Verify `compact` is NOT called when the size is below the cap
  - Verify methods not on the list are not modified

  Run: `npm test -- tests/session-guards.test.ts` — must pass.

---

## Task 7: Pi RPC types extension

**Files:**
- Modify: `src/pi-rpc/types.ts`
- Modify: `src/pi-rpc/client.ts`
- Create: `tests/pi-rpc-types.test.ts`

Extend the Pi RPC type surface with all session/queue/retry/model commands and events.

- [ ] **Step 1: Read current `types.ts`**

  Read `src/pi-rpc/types.ts` fully before editing. Note existing command and event union types.

- [ ] **Step 2: Add new commands to types**

  Add to the command discriminated union (or equivalent type):

  **Session lifecycle:**
  `new_session`, `switch_session`, `fork`, `clone`, `set_session_name`, `compact`, `set_auto_compaction`, `list_sessions`, `get_session_stats`, `get_messages`, `export_session_jsonl`, `export_html`, `delete_session`

  **Queue:**
  `steer`, `follow_up`, `clear_queue`, `set_steering_mode`, `set_follow_up_mode`

  **Retry:**
  `set_auto_retry`, `abort_retry`

  **Model:**
  `cycle_model`, `get_available_models`, `set_thinking_level`, `cycle_thinking_level`

  Each command type should include its relevant payload fields (e.g., `switch_session` needs `{ sessionId: string }`, `set_session_name` needs `{ name: string }`, `export_session_jsonl` needs `{ destinationPath: string }`).

- [ ] **Step 3: Add new events to types**

  Add to the event discriminated union:

  `queue_update`, `auto_retry_start`, `auto_retry_end`, `compaction_start`, `compaction_end`, `extension_error`, `session_info_changed`, `session_switched`

  Each event type should include the fields the runtime emits (e.g., `session_info_changed` includes `{ sessionId, name, messageCount }`; `compaction_start` includes `{ reason: string }`).

- [ ] **Step 4: Extend `PiRpcResponse`**

  Add an optional `result?: unknown` field to `PiRpcResponse` (or its equivalent). The typed client helpers (Step 5) narrow this to `T` via a generic.

- [ ] **Step 5: Add typed helpers to `client.ts`**

  Add `sendWithResult<T>(command: PiRpcCommand): Promise<T>` that sends the command and returns `response.result as T`, throwing if `response.error` is set.

  Add typed convenience wrappers for each new command (e.g., `listSessions(): Promise<SessionInfo[]>`, `switchSession(sessionId: string): Promise<void>`, `exportSessionJsonl(destinationPath: string): Promise<void>`).

- [ ] **Step 6: Tests**

  In `tests/pi-rpc-types.test.ts`:
  - Verify `sendWithResult` returns `response.result` on success and throws on `response.error`
  - Verify a `list_sessions` command roundtrip via an in-memory channel mock (reuse the in-memory channel helper pattern from Phase 3a tests if one exists)

  Run: `npm test -- tests/pi-rpc-types.test.ts` — must pass.

---

## Task 8: Pi RPC server — wire `AgentSessionRuntime`

**Files:**
- Modify: `src/agent/pi-rpc-server.ts`
- Create: `tests/pi-rpc-sessions.test.ts`
- Create: `tests/pi-rpc-queue.test.ts`

Refactor the Pi RPC server to be driven by an `AgentSessionRuntime` rather than a raw `Agent`. The runtime provides session switching, queue management, and all the new commands from Task 7.

- [ ] **Step 1: Read current `pi-rpc-server.ts`**

  Read the file fully before editing. Note how the current `Agent` is constructed and how events are subscribed.

- [ ] **Step 2: Constructor refactor**

  Change the constructor signature to accept `runtime: AgentSessionRuntime` instead of constructing an `Agent` internally.

  Remove direct `Agent` construction from the server. The caller (`worker.ts`, Task 9) is responsible for constructing the runtime.

- [ ] **Step 3: Session event subscription**

  Subscribe to the runtime's session-lifecycle events and translate them to Pi RPC events:

  - Runtime `session_switched` → emit `PiRpcEvent { type: "session_switched", ... }`
  - Runtime `session_info_changed` → emit `PiRpcEvent { type: "session_info_changed", ... }`
  - Runtime `compaction_start` → emit `PiRpcEvent { type: "compaction_start", ... }`
  - Runtime `compaction_end` → emit `PiRpcEvent { type: "compaction_end", ... }`
  - Runtime `extension_error` → emit `PiRpcEvent { type: "extension_error", ... }`
  - Runtime `queue_update` → emit `PiRpcEvent { type: "queue_update", ... }`

  Use `runtime.setRebindSession(callback)` (or equivalent) to re-subscribe when the active session changes. Re-apply `applySessionGuards(session)` on every rebind.

- [ ] **Step 4: Handle new commands**

  Add a handler for each new command from Task 7:

  - `new_session` → `runtime.newSession()`; emit `session_switched`
  - `switch_session` → `runtime.switchSession(params.sessionId)`
  - `fork` → `runtime.fork()`
  - `clone` → `runtime.clone()`
  - `set_session_name` → `runtime.setSessionName(params.name)`
  - `compact` → `runtime.currentSession.compact(params.reason ?? "manual")`
  - `set_auto_compaction` → `runtime.setAutoCompaction(params.enabled)`
  - `list_sessions` → `sendWithResult(await runtime.listSessions())`
  - `get_session_stats` → `sendWithResult(await runtime.getSessionStats())`
  - `get_messages` → `sendWithResult(await runtime.currentSession.getMessages())`
  - `export_session_jsonl` → read OPFS session file bytes, call `fs_copy_in` Tauri command (Task 10), respond ok
  - `export_html` → `sendWithResult(await runtime.currentSession.exportHtml())`
  - `delete_session` → `runtime.deleteSession(params.sessionId)`
  - `steer` → `runtime.currentSession.steer(params.text)`
  - `follow_up` → `runtime.currentSession.followUp(params.text)`
  - `clear_queue` → `runtime.clearQueue()`
  - `set_steering_mode` → `runtime.setSteeringMode(params.mode)`
  - `set_follow_up_mode` → `runtime.setFollowUpMode(params.mode)`
  - `set_auto_retry` → `runtime.setAutoRetry(params.enabled)`
  - `abort_retry` → `runtime.abortRetry()`
  - `cycle_model` → `runtime.cycleModel()`
  - `get_available_models` → `sendWithResult(await runtime.getAvailableModels())`
  - `set_thinking_level` → `runtime.setThinkingLevel(params.level)`
  - `cycle_thinking_level` → `runtime.cycleThinkingLevel()`

  For each command, catch thrown errors, log them, and return `{ error: err.message }` in the `PiRpcResponse`.

- [ ] **Step 5: Tests**

  `tests/pi-rpc-sessions.test.ts`: using an in-memory mock runtime:
  - `new_session` triggers `session_switched` event on the Pi RPC channel
  - `list_sessions` returns a result via `sendWithResult`
  - `delete_session` calls runtime's delete method without error
  - `switch_session` emits `session_switched` on the channel

  `tests/pi-rpc-queue.test.ts`: using the same in-memory mock runtime:
  - `steer` calls runtime's steer method
  - `set_auto_retry` toggles the flag
  - `cycle_model` calls the runtime method

  Run: `npm test -- tests/pi-rpc-sessions.test.ts tests/pi-rpc-queue.test.ts` — must pass.

---

## Task 9: Rewrite agent worker to use `AgentSessionRuntime`

**Files:**
- Modify: `src/agent/worker.ts`
- Create: `src/agent/null-resource-loader.ts`

Replace the raw `Agent` construction in the worker with `createAgentSessionFromServices` + `createAgentSessionRuntime` from pi-coding-agent.

- [ ] **Step 0: Spike — pick the tool-injection shape**

  Per resolved decision #1, the tool-injection mechanism for `createAgentSessionFromServices` must be confirmed against pi-coding-agent 0.74.0's actual API before writing Step 5.

  Read these files to determine the canonical shape:
  - `node_modules/@earendil-works/pi-coding-agent/dist/core/agent-session-services.d.ts`
  - `node_modules/@earendil-works/pi-coding-agent/dist/core/agent-session-config.d.ts` (if present)
  - `node_modules/@earendil-works/pi-coding-agent/dist/index.d.ts` (for re-exports / option type aliases)

  Decide between:
  - `noTools: "builtin"` + `customTools: gatedTools[]` (SDK-canonical)
  - `baseToolsOverride: Record<string, AgentTool>` (lower-level direct construction)
  - Something else the API actually exposes

  Write the chosen shape (and the option type used) as a comment at the top of `src/agent/worker.ts` so future readers know which decision was made and why. Use whichever the installed 0.74.0 surface supports cleanly — if both work, prefer the SDK-canonical path.

- [ ] **Step 1: Read current `worker.ts`**

  Read the file fully. Note how `Agent` is currently constructed, how the fetch polyfill is installed, and how the Pi RPC server is instantiated.

- [ ] **Step 2: Create `NullResourceLoader`**

  Create `src/agent/null-resource-loader.ts`:

  Implement pi-coding-agent's `ResourceLoader` interface with empty/no-op results:
  - `discoverResources()` returns `{ skillPaths: [], promptPaths: [], themePaths: [] }`
  - Any other required methods return appropriate empty values

  This is a placeholder for Phase 4b's `ResourceLoaderAdapter`.

- [ ] **Step 3: `navigator.storage.persist()` opt-in**

  At the very top of the worker initialization sequence (before any other async work), add:

  ```ts
  try {
    const persisted = await navigator.storage.persist();
    if (!persisted) {
      console.warn("[worker] navigator.storage.persist() returned false — OPFS may be evictable under storage pressure");
    }
  } catch (e) {
    console.warn("[worker] navigator.storage.persist() failed:", e);
  }
  ```

- [ ] **Step 4: Initialize OPFS stub**

  Call `await initOPFSStub()` (from Task 2) to pre-populate the shadow tree from any persisted OPFS files before the runtime is constructed.

- [ ] **Step 5: Resolve bundled `models.json` path**

  Per resolved decision #4, fetch the bundled `models.json` resource via the new `read_resource` Tauri command (added in Task 10 Step 5).

  Add an import: `import { invoke } from "@tauri-apps/api/core";`

  Then before constructing the runtime:

  ```ts
  // Fetch bundled models.json content as text; cache to OPFS so ModelRegistry
  // can use the OPFS path (which our node:fs stub serves) as its config path.
  const modelsJsonContent: string = await invoke("read_resource", { name: "models.json" });
  const modelsJsonPath = "/opfs/models.json";  // path inside our OPFS-backed node:fs stub
  await writeFileSync(modelsJsonPath, modelsJsonContent);  // sync; OPFS stub
  ```

  Note: `writeFileSync` is from the OPFS-backed `node:fs` stub created in Task 2. The path convention (`/opfs/...`) should match whatever Task 2 settled on. Adjust as needed.

- [ ] **Step 6: Construct runtime**

  Use the tool-injection shape chosen in Step 0:

  ```ts
  const authStorage = new StrongholdAuthStorage();
  const session = await createAgentSessionFromServices({
    cwd: VIRTUAL_CWD,             // existing constant
    // Tool injection shape per Step 0 spike — either:
    //   noTools: "builtin", customTools: gatedTools
    // or:
    //   baseToolsOverride: Object.fromEntries(gatedTools.map(t => [t.name, t]))
    // Use whichever matches the installed pi-coding-agent surface.
    tools: gatedTools,            // Phase 3a permission-gated tools, unchanged (replace with chosen shape)
    authStorage,
    settingsManager: SettingsManager.inMemory(),
    modelRegistry: ModelRegistry.create(authStorage, modelsJsonPath),
    resourceLoader: new NullResourceLoader(),
  });
  const runtime = createAgentSessionRuntime(session);
  applySessionGuards(runtime.currentSession);
  ```

  Set `VIRTUAL_CWD` to the same virtual cwd used previously (likely `/workspace` or similar — check the existing constant).

- [ ] **Step 7: Wire runtime into Pi RPC server**

  Pass `runtime` to the Pi RPC server constructor (now accepting `AgentSessionRuntime` per Task 8):

  ```ts
  const rpcServer = new PiRpcServer(runtime);
  ```

  Remove the previous `Agent`-based construction.

- [ ] **Step 8: OPFS pruning sweep**

  Per resolved decision #5, sweep stale OPFS session files at worker startup. Forked-then-deleted branches and other orphaned files leak otherwise.

  After the runtime is constructed and `runtime.listSessions()` has populated, but before the worker accepts Pi RPC commands:

  ```ts
  // Pruning sweep: delete OPFS session files for IDs not in listSessions().
  try {
    const liveIds = new Set((await runtime.listSessions()).map(s => s.id));
    const sessionDirHandle = await getOpfsSessionDirHandle();  // helper from Task 1's opfs-fs-root.ts
    for await (const [name, handle] of sessionDirHandle.entries()) {
      if (handle.kind !== "file") continue;
      // Session files are named like `<sessionId>.jsonl`.
      const id = name.endsWith(".jsonl") ? name.slice(0, -".jsonl".length) : null;
      if (id && !liveIds.has(id)) {
        await sessionDirHandle.removeEntry(name);
        console.log(`[worker] pruned stale OPFS session file: ${name}`);
      }
    }
  } catch (e) {
    console.warn("[worker] OPFS pruning sweep failed (non-fatal):", e);
  }
  ```

  The helper `getOpfsSessionDirHandle()` should be added to `src/agent/opfs-fs-root.ts` in Task 1 if not already present (returns the `FileSystemDirectoryHandle` for the sessions subdir). If Task 1 didn't include it, add it here as part of Step 8.

  Wrap the entire sweep in try/catch — pruning failures should NEVER block worker startup. Log and continue.

- [ ] **Step 9: Manual smoke test**

  After all automated tests pass:
  - `npm run dev`
  - Open the Android emulator (or desktop dev build)
  - Check browser console / worker log for no errors
  - Send a prompt in the chat — verify it is processed and a response appears
  - Send a second prompt to verify the session persists within the worker lifecycle
  - Verify the pruning sweep log appears at startup (will show nothing pruned on first run; create + delete a session and restart to see it prune)

  Document any issues found as known limitations in Task 12.

---

## Task 10: `fs_copy_in` + `read_resource` Tauri commands

**Files:**
- Modify: `src-tauri/src/fs_bridge.rs`
- Modify: `src-tauri/src/lib.rs`
- Modify: `src-tauri/tauri.conf.json` (bundle `models.json` as a resource)
- Create: `src-tauri/resources/models.json`

Adds two Tauri commands:
- `fs_copy_in`: write decoded content from an OPFS file into Tauri's `app_data_dir` (used by `export_session_jsonl`).
- `read_resource`: read a bundled resource file by name (used by Task 9 Step 5 to fetch `models.json`).

- [ ] **Step 1: Read `fs_bridge.rs`**

  Read `src-tauri/src/fs_bridge.rs` fully. Note `validated_path` and `enforce_approval` helper functions used by existing commands.

- [ ] **Step 2: Implement `fs_copy_in`**

  Add to `fs_bridge.rs`:

  ```rust
  #[tauri::command]
  pub async fn fs_copy_in(
      app: tauri::AppHandle,
      store: tauri::State<'_, ApprovalStore>,
      path: String,
      content_base64: String,
  ) -> Result<(), String> {
      let target = validated_path(&app, &path)?;
      enforce_approval(&store, "write_export", &path)?;
      let content = base64::engine::general_purpose::STANDARD
          .decode(&content_base64)
          .map_err(|e| format!("base64 decode error: {e}"))?;
      if let Some(parent) = target.parent() {
          std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
      }
      std::fs::write(&target, &content).map_err(|e| e.to_string())?;
      Ok(())
  }
  ```

  The `"write_export"` scope is a new approval scope. Pre-grant it as a session-level auto-approval in `approval_policy.rs` for the exports subdirectory (e.g., `{app_data}/exports/`) — export is user-initiated from the UI, so prompting for approval on every export click would be hostile UX. Add a constant `EXPORT_AUTO_SCOPE` and call `store.auto_grant("write_export", "exports/*")` at app startup in `lib.rs`.

- [ ] **Step 3: Register the command**

  In `src-tauri/src/lib.rs`, add `fs_copy_in` to the `invoke_handler` macro alongside the existing `fs_bridge` commands.

- [ ] **Step 4: Implement `read_resource`**

  Per resolved decision #4, add a Tauri command that reads a bundled resource file by name, used by the worker to fetch `models.json` at startup.

  Add to `fs_bridge.rs`:

  ```rust
  #[tauri::command]
  pub async fn read_resource(
      app: tauri::AppHandle,
      name: String,
  ) -> Result<String, String> {
      // Allowlist of bundled resource names we'll serve.
      const ALLOWED: &[&str] = &["models.json"];
      if !ALLOWED.contains(&name.as_str()) {
          return Err(format!("read_resource: name not allowlisted: {name}"));
      }
      let resource_path = app
          .path()
          .resolve(&format!("resources/{name}"), tauri::path::BaseDirectory::Resource)
          .map_err(|e| e.to_string())?;
      std::fs::read_to_string(&resource_path).map_err(|e| e.to_string())
  }
  ```

  Register `read_resource` in `lib.rs`'s `invoke_handler` macro alongside `fs_copy_in`.

- [ ] **Step 5: Create `src-tauri/resources/models.json`**

  Per resolved decision #4, ship a minimal `models.json` with the providers PiDroid supports out of the box. Use the schema pi-coding-agent expects (check `node_modules/@earendil-works/pi-coding-agent/dist/core/model-registry.d.ts` or the spec for the shape).

  Minimal starter content (adjust schema as needed after reading pi-coding-agent's expected format):

  ```json
  {
    "providers": [
      {
        "id": "anthropic",
        "name": "Anthropic",
        "models": [
          { "id": "claude-sonnet-4-5", "name": "Claude Sonnet 4.5" },
          { "id": "claude-opus-4-1", "name": "Claude Opus 4.1" }
        ]
      },
      {
        "id": "openai",
        "name": "OpenAI",
        "models": [
          { "id": "gpt-4o", "name": "GPT-4o" },
          { "id": "gpt-4o-mini", "name": "GPT-4o mini" }
        ]
      }
    ]
  }
  ```

  Modify `src-tauri/tauri.conf.json` to bundle this resource. Add to the `bundle.resources` array:

  ```json
  "bundle": {
    ...
    "resources": ["resources/models.json"]
  }
  ```

  (If `bundle.resources` already exists from earlier phases, append; otherwise add the field.)

- [ ] **Step 6: Tests**

  Append to the `fs_bridge` test module in `fs_bridge.rs`:
  - Happy path: `fs_copy_in` with valid base64 writes the expected bytes to the target path
  - Path traversal rejection: `fs_copy_in` with `../../etc/passwd` is rejected by `validated_path`
  - Invalid base64: returns an error rather than panicking
  - `read_resource` happy path: reads `models.json` and returns its content (requires a test fixture or mocked AppHandle)
  - `read_resource` rejects non-allowlisted names: e.g. `read_resource("../../etc/passwd")` returns Err

  Run: `cd /path/to/pidroid/src-tauri && cargo test fs_bridge` — must pass.

---

## Task 11: SessionList UI + Sessions tab + ChatView updates

**Files:**
- Create: `src/ui/SessionList.tsx`
- Create: `src/ui/SessionsView.tsx`
- Modify: `src/App.tsx`
- Modify: `src/ui/ChatView.tsx`

Adds the Sessions tab and wires the new Pi RPC events into the chat header.

- [ ] **Step 1: `SessionList` component**

  Create `src/ui/SessionList.tsx`. Props: `sessions: SessionInfo[], onSwitch: (id: string) => void, onAction: (action: SessionAction, id: string) => void`.

  Renders a flat list of sessions (no tree view in Phase 4a — tree view is Phase 5). Each row shows the session name and a relative timestamp. Long-press (or three-dot menu on desktop) reveals:
  - Rename (calls `set_session_name` Pi RPC)
  - Fork (calls `fork` Pi RPC)
  - Export JSONL (calls `export_session_jsonl` Pi RPC with a destination path prompt)
  - Delete (calls `delete_session` Pi RPC with a confirmation dialog)

  Active session is visually highlighted (bold or accent color, consistent with Phase 3a's styling conventions).

- [ ] **Step 2: `SessionsView` component**

  Create `src/ui/SessionsView.tsx`. Wraps `SessionList`:
  - On mount, calls `listSessions()` Pi RPC and populates the list
  - "New session" button calls `new_session` Pi RPC
  - Switching a session calls `switchSession(id)` then navigates to the Chat tab

  Subscribes to `session_info_changed` and `session_switched` events to keep the list fresh.

- [ ] **Step 3: Add Sessions tab to `App.tsx`**

  Read `src/App.tsx` fully before editing. Add a "Sessions" tab between "Chat" and "Settings" in the tab bar. Wire it to render `SessionsView`. Preserve all Phase 3a changes (`ExtensionUIHost` mount, etc.) unchanged.

- [ ] **Step 4: Update `ChatView`**

  Read `src/ui/ChatView.tsx` fully before editing. Add subscriptions to:
  - `session_info_changed` → update the session name in the chat header
  - `session_switched` → clear the message list and reload for the new session
  - `queue_update` → render a badge on the queue (e.g., "2 queued")
  - `compaction_start` → show a non-blocking banner: "Compacting session…"
  - `compaction_end` → hide the compaction banner

  The session name should appear in the chat header alongside the model name (if already shown). If the header doesn't exist yet, create a minimal one.

---

## Task 12: Self-review and acceptance

**Files:** No new files. Read-only verification pass.

- [ ] **Step 1: Full test suite**

  Run `npm test` from the repo root. Must pass with zero failures.

  Run `cd src-tauri && cargo test` from the repo root. Must pass with zero failures.

  If any test fails: fix the root cause, do not comment out or skip.

- [ ] **Step 2: Spec coverage table**

  Verify each Phase 4a commitment is implemented:

  | Spec item | Task | Status |
  |---|---|---|
  | Sessions in OPFS via `node:fs` stub redirect | Task 1 + 2 | |
  | `navigator.storage.persist()` at worker startup | Task 9 | |
  | `AgentSessionRuntime` + `createAgentSessionFromServices` | Task 9 | |
  | 16 MB JSONL soft-cap → compaction | Task 6 | |
  | Credential scrubbing (§10.9) on user inputs | Task 5 + 6 | |
  | Session lifecycle Pi RPC commands | Task 7 + 8 | |
  | Queue Pi RPC commands | Task 7 + 8 | |
  | Retry Pi RPC commands | Task 7 + 8 | |
  | Model Pi RPC commands | Task 7 + 8 | |
  | Pi RPC events (queue_update, compaction, session_switched, etc.) | Task 7 + 8 | |
  | `export_session_jsonl` + `fs_copy_in` Tauri command | Task 8 + 10 | |
  | `SessionList` UI (flat list, long-press actions) | Task 11 | |
  | Sessions tab in `App.tsx` | Task 11 | |
  | `ChatView` session header + queue badge + compaction banner | Task 11 | |
  | Phase 3a infrastructure preserved unchanged | All tasks | |

- [ ] **Step 3: Manual smoke test sign-off**

  - [ ] Open app → worker starts without console errors
  - [ ] `navigator.storage.persist()` log line appears (or the "returned false" warning)
  - [ ] Send a prompt → response appears in chat
  - [ ] Navigate to Sessions tab → session list loads with current session
  - [ ] Create a new session → switches to new empty chat
  - [ ] Switch back to original session → original messages reload
  - [ ] Rename a session → name updates in header and list
  - [ ] Export JSONL → file appears in `app_data_dir/exports/`
  - [ ] Fork a session → new session with copied history appears
  - [ ] Delete a session → removed from list; cannot be recovered

- [ ] **Step 4: Known limitations documentation**

  Record the following as known limitations (no code changes required — these are accepted deferred work):

  1. **Assistant-side scrubbing:** Phase 4a scrubs credentials in user-sent text only (before `prompt`/`steer`/`followUp` calls). Assistant responses that echo back credentials are NOT scrubbed before being written to JSONL — full assistant-side scrubbing is Phase 4b.
  2. **`SettingsManager.inMemory()`:** Settings reset on every agent worker restart. Per-session settings persistence (reading/writing a `settings.json` in `app_data_dir`) is Phase 4b.
  3. **`ModelRegistry.create(authStorage, "")`:** No `models.json` path — model registry discovers models only from the auth storage providers, not from a static configuration file. Sufficient for Phase 4a; wiring a static `models.json` via `fs_bridge` is Phase 4b.
  4. **OPFS shadow tree cold start:** `readdirSync` and `existsSync` rely on an in-memory shadow tree populated via `initOPFSStub()` on worker start. Files created in a previous worker session are rediscovered at startup, but files created via any path not tracked by the shadow tree may not appear. No known scenario where this causes data loss (SessionManager's directory layout is deterministic), but it is a correctness gap.
  5. **OPFS pruning:** Deleted sessions leave orphaned OPFS files until a pruning sweep is implemented. Phase 5.
  6. **`delete_session` Pi RPC:** Not present in the phases overview's enumerated list. Added here because the SessionList's Delete affordance (Task 11) requires a server-side handler. Confirmed in-scope for Phase 4a (see Open Question 2 below).
  7. **`NullResourceLoader`:** Extensions are not loaded in Phase 4a. The `permission-gate` extension from Phase 3a remains loaded (it is bundled in `src/extensions-default/`, not loaded via `ResourceLoader`). Phase 4b wires the full `ResourceLoaderAdapter`.
  8. **SessionList tree view:** Phase 4a renders a flat list only. The full tree view (branches, forks displayed as a tree) is Phase 5.

---

## Self-review

### Spec coverage

Phase 4a covers the "Sessions" subsection of §5.2, §6 session/queue/retry/model commands and events, §10.8 (16 MB cap + compaction), and §10.9 (credential scrubbing — user inputs only).

**Explicitly deferred to Phase 4b or later:**
- Extensions system (§5.1 full ExtensionUIHost, §7 full primitive set, §7.3 approval flow, §7.4 self-modification cycle)
- `ResourceLoaderAdapter` (§5.2)
- Skills/prompt infrastructure (§5.1 SkillInvocationMessage, Phase 5 command palette dependency)
- Full assistant-side credential scrubbing (§10.9 partial)
- Per-session settings persistence
- SessionList tree view (§5.1)
- OPFS pruning sweep

### Architecture B invariants preserved

- Sessions → OPFS ✓
- Everything else → Tauri `app_data_dir` via `fs_bridge` ✓
- `approval_policy` enforcement unchanged ✓
- Stronghold credentials unchanged ✓
- Phase 3a `extension_ui_request`/`response` plumbing unchanged ✓
- `permission-gate` extension unchanged ✓
- `fs_bridge` dangerous-path gates unchanged ✓

### Testing strategy

Each task has its own test file. Tests are independent and can be run per-task during implementation. The full suite (`npm test` + `cargo test`) is required green before Task 12 sign-off.

---

## Resolved decisions (originally open questions, decided 2026-05-17)

1. **Tool injection method:** **Spike during Task 9.** Implementer reads `node_modules/@earendil-works/pi-coding-agent/dist/core/agent-session-services.d.ts` first and picks whichever of `noTools: "builtin"` + `customTools` vs `baseToolsOverride` actually matches the installed 0.74.0 surface. Whichever shape is canonical wins; document the choice in code comments.

2. **`delete_session` scope:** **In Phase 4a.** Already wired into Tasks 7 (types), 8 (server handler), and 11 (SessionList UI). The Delete affordance ships.

3. **Assistant-side scrubbing scope:** **Deferred to Phase 4b.** Phase 4a scrubs user input only via `session-guards.ts`. Assistant responses pass through unscrubbed for Phase 4a. Rationale: the threat model already assumes the LLM provider sees the prompt, so the marginal value of assistant-side scrubbing is low; Phase 4b's extension event bus gives a cleaner hook for it later.

4. **Bundled `models.json` wiring:** **In Phase 4a.** Wire `fs_bridge` to serve a bundled `models.json` resource so `ModelRegistry.create(authStorage, path)` gets a real path. Adds a `read_resource` Tauri command to Task 10, a bundled `src-tauri/resources/models.json` file, and an updated Step 5 of Task 9 that resolves the bundled path before constructing the registry.

5. **OPFS pruning sweep:** **In Phase 4a.** Adds a new Step 8 to Task 9: at worker startup, after the runtime is constructed and `runtime.listSessions()` has populated, sweep OPFS session dir for files whose IDs aren't in the listSessions result and delete them. Prevents disk bloat from forked-then-deleted branches.

---

## Original open questions (kept for traceability)

The following are the original questions verbatim, preserved so future readers can see the trade-off context that led to each decision above.

1. **`noTools: "builtin"` vs `baseToolsOverride`:** When constructing `AgentSessionConfig` via `createAgentSessionFromServices`, what is the preferred mechanism for injecting our Phase 3a permission-gated custom tools? Is it `noTools: "builtin"` plus `customTools: gatedTools`, or `baseToolsOverride: gatedTools`, or something else? The answer affects Step 5 of Task 9.

2. **`delete_session` scope:** The phases overview's enumerated Pi RPC list does not include `delete_session`. The SessionList Delete affordance (Task 11, long-press menu) needs a server-side handler. Confirm: is `delete_session` in scope for Phase 4a (preferred — keeps the SessionList fully functional), or should the Delete affordance be cut from Phase 4a and deferred to Phase 4b?

3. **`ModelRegistry.create(authStorage, "")` with no `models.json`:** Is a no-`models.json` registry acceptable for Phase 4a (model list derived from auth providers only), or should we wire `fs_bridge` to serve a bundled `models.json` now? If the latter, provide the expected path of the bundled file.

4. **Assistant-side scrubbing scope:** Phase 4a scrubs credentials in user input only. Should assistant responses also be scrubbed before JSONL write in Phase 4a, or is Phase 4b acceptable? If Phase 4a, note that it requires hooking the streaming response pipeline (likely in `pi-rpc-server.ts` on the `message_update` event handler) — doable but adds scope.

5. **OPFS pruning sweep:** Defer to Phase 5? Or implement a minimal sweep (delete OPFS files for sessions no longer in the `runtime.listSessions()` result) as part of Task 9's worker startup?
