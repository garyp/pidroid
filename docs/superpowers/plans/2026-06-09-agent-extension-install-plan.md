# Agent-driven Extension Install

**Date:** 2026-06-09
**Status:** Draft

---

## Goal

Allow the pi-coding-agent to generate extension source code (a self-contained CJS bundle) and install it into the running session — writing it to OPFS at `/home/user/.pi/resources/extensions/<name>.js` and activating it immediately — subject to explicit user approval before any write occurs.

The end-to-end flow:

1. Agent calls a new `install_extension` tool (registered as a custom tool).
2. The tool handler in the worker emits a `request_platform_approval` UI request showing the extension name and full source diff.
3. The user taps Allow or Deny.
4. On Allow: the handler writes the bundle to OPFS, primes the sync handle, triggers a reload of `OPFSResourceLoader`, then asks the running `AgentSession` to re-bind its extension runner so the new extension is live.
5. On Deny: the tool returns a clear denial message to the agent.

---

## Non-goals

- Installing extensions from URLs or npm packages (source is generated inline by the agent).
- UI for browsing / uninstalling extensions (separate feature).
- Restarting the worker process. The reload must work in-process.
- Any changes to Rust `fs_bridge.rs` or `approval_policy.rs`. The OPFS write stays in JS; the Rust-side `write_extensions` approval gate remains dead code for this architecture (documented but not wired).
- Persistent approval memory across worker restarts (the approval sheet is shown every time the agent calls the tool in a fresh session).

---

## Prerequisites

- The OPFS handle pool (`initOPFSStub` / `primeSyncHandle`) is already live before this tool is ever called (guaranteed by worker boot).
- `OPFSResourceLoader` is the only `ResourceLoader` implementation in use; no fallback path is needed.
- The test seam's `writeResource` op (which uses the raw `navigator.storage` DOM API) confirms that writing from inside the worker does not require Tauri IPC.

---

## Implementation tasks

### 1. New RPC command and response types — `src/pi-rpc/types.ts`

Add to the `PiRpcCommand` union:

```ts
| {
    id: string;
    type: "install_extension";
    /** Filename stem (no .js); must match /^[a-zA-Z0-9_-]+$/. */
    name: string;
    /** Full CJS bundle source to write. */
    source: string;
  }
```

Add a new wire result type `InstallExtensionResult`:

```ts
export interface InstallExtensionResult {
  /** Absolute OPFS path the bundle was written to. */
  path: string;
}
```

The existing `PiRpcResponse<T>` envelope carries the result when `success: true`, and `error` when denied or failed.

### 2. `install_extension` tool definition — new file `src/agent/install-extension-tool.ts`

Define a `ToolDefinition` (matching the `@earendil-works/pi-coding-agent` shape) that the agent can call. The tool:

- Name: `"install_extension"` (shown to the LLM and in tool execution events)
- Description: concise one-liner for the LLM system prompt
- Input schema: `{ name: string, source: string }` — `name` is the extension stem, `source` is the complete CJS bundle
- Handler: calls back into the RPC server via a callback ref (see task 3)

The tool accepts the same `name`/`source` that the RPC `install_extension` command carries. The factory function takes a `requestInstall` callback so the definition can be constructed before the RPC server exists:

```ts
export function createInstallExtensionTool(
  requestInstall: (name: string, source: string) => Promise<{ path: string }>,
): ToolDefinition<{ name: string; source: string }, string>
```

Return value to the LLM: a short success string (`"Extension '<name>' installed at <path>"`) or an error string that the agent can relay to the user.

Register this tool in `src/agent/worker.ts` alongside the other `gatedToolDefs`. It does NOT go through `gateToolDef` because it has its own approval gate (the approval sheet); double-gating would show two dialogs.

### 3. Handler in `src/agent/pi-rpc-server.ts`

Add a `install_extension` case to `handleCommand`. The handler:

1. **Validate inputs.** `name` must match `/^[a-zA-Z0-9_-]+$/` and be non-empty; `source` must be a non-empty string. Fail fast with a descriptive error on invalid input.

2. **Emit approval request.** Call `requestUI("request_platform_approval", { token: "", action: "install_extension", target: `${name}.js`, description: "The agent wants to install an extension: <name>. Review the source before approving." })`. Because there is no Rust-side approval token (the OPFS write stays in JS), use an empty string for `token`. The `handlePlatformApproval` handler in `ExtensionUIHost` will call `invoke("approval_grant", { token: "" })` — this will either succeed as a no-op or fail harmlessly; either path is fine because the decision is already captured in the `UIResult`. What matters is the `UIResult.ok` flag returned by `requestUI`.

   **Open question (see below):** Whether passing `token: ""` to `approval_grant` in Rust is safe. If it throws, `handlePlatformApproval` returns `{ ok: false, error: ... }` which the handler must treat as denial, not as a hard error. Investigate before implementation; an alternative is a new `ExtensionUIMethod` that bypasses `approval_grant` entirely (see task 6 option B).

3. **On denial.** Send `{ type: "response", id, success: false, error: "user denied extension install" }`.

4. **On approval.** Write the bundle to OPFS:
   - Compute `bundlePath = extensionBundlePath(name)` from `src/stubs/opfs-paths.ts`.
   - Call `await primeSyncHandle(pathParts(bundlePath))` to prime the handle before writing.
   - Call `writeFileSync(bundlePath, source)` (the OPFS-backed sync write; same pattern used for `models.json` in worker boot).
   - Call `await options.resourceLoader?.reloadExtensions?.(cwd)` — see task 4.
   - Call `await currentSession.reload()` — see task 5.
   - Respond with `ackResult({ path: bundlePath } satisfies InstallExtensionResult)`.

5. **On write failure.** Catch synchronous throws from `writeFileSync` and async throws from `reloadExtensions` / `session.reload()`. Send a failure response with the error message. Do not leave a partially-written bundle; if `writeFileSync` succeeds but `reloadExtensions` throws, log the error and still respond success (the file is on disk and will be picked up on next worker restart).

Add `resourceLoader` (already in `PiRpcServerOptions`) and a `cwd` reference to the handler's closure — both are already present.

### 4. Reload capability in `src/agent/opfs-resource-loader.ts`

`loadExtensionsAsync()` already refreshes `_extensionsResult` on each call. What's missing is a public entry point that `pi-rpc-server.ts` can call without needing to know about `cwd`.

Add a `reloadExtensions(cwd: string): Promise<void>` method to `OPFSResourceLoader`:

```ts
async reloadExtensions(cwd: string): Promise<void> {
  await this.loadExtensionsAsync(cwd);
}
```

This is intentionally thin — `loadExtensionsAsync` already does the right thing. The method exists to give the RPC server a typed call site that does not require casting `ResourceLoader` to `OPFSResourceLoader`.

Because `ResourceLoader` (upstream interface) does not declare `reloadExtensions`, the RPC server must narrow the type. Options:

- **Option A (preferred):** Widen `PiRpcServerOptions.resourceLoader` to `ResourceLoader & { reloadExtensions?: (cwd: string) => Promise<void> }` so the call is optional and type-safe without importing `OPFSResourceLoader` into `pi-rpc-server.ts`.
- **Option B:** Pass a separate `reloadExtensions?: (cwd: string) => Promise<void>` callback in `PiRpcServerOptions` (same pattern as `primeOpfsFile`). Cleaner separation but adds one more option field.

Either option avoids importing `OPFSResourceLoader` directly into the server module.

### 5. Runtime re-registration — `AgentSession.reload()`

The upstream `AgentSession.reload()` method re-runs `bindExtensions` internally, re-reading `resourceLoader.getExtensions()` at call time. Because `reloadExtensions` in task 4 updates `_extensionsResult` before `session.reload()` is called, `getExtensions()` returns the updated result and the new extension factory is registered with the running session's `ExtensionRunner`.

**Verification needed (open question — see below):** Confirm that `reload()` is safe to call mid-session (i.e. while no agent turn is in progress). The handler should guard with a check that no prompt is currently running before calling `session.reload()`. If upstream does not provide a `isRunning` / `isIdle` getter, use a simple flag in the RPC server that is set during `prompt` and cleared on `agent_end`.

### 6. Approval UI — `src/ui/extension-ui-handlers.ts` and `src/ui/ExtensionUIHost.tsx`

**Option A (minimal — reuse existing `request_platform_approval` sheet):**

The existing `ApprovalSheet` already renders action, target, and description. For extension install, `description` carries the first N characters of the source (truncated for readability) or a summary. No new UI component needed. The only change is that `handlePlatformApproval` must tolerate an empty `token` (see task 3 open question).

**Option B (new `ExtensionUIMethod` — preferred for correctness):**

Add `"install_extension_approval"` to `ExtensionUIMethod` in `types.ts`. Add a new `InstallExtensionApprovalParams` type carrying `{ name: string; sourcePreview: string }`. Add a `handleInstallExtensionApproval` function in `extension-ui-handlers.ts` that does NOT call `approval_grant` (no Rust token). Wire it in `ExtensionUIHost.tsx`.

This avoids the `approval_grant(token: "")` ambiguity entirely and allows a richer UI (e.g. a scrollable source preview pane) without modifying the existing `ApprovalSheet` contract.

**Recommendation:** Start with Option A (empty-token path) and measure whether `approval_grant("")` throws. If it does, switch to Option B before merging.

### 7. Agent-facing surface — `src/agent/install-extension-tool.ts` (continued)

The `install_extension` tool (task 2) is the preferred surface. A slash command is explicitly not the right fit because slash commands are user-initiated, not agent-initiated; the agent needs a tool call that appears in the tool-execution event stream so the UI can show a progress indicator.

The tool must be registered with `noTools: "builtin"` already in effect (it is a custom tool, not a builtin), so it goes into the `customTools` array passed to `createAgentSessionFromServices` in `worker.ts`.

The `requestInstall` callback passed to `createInstallExtensionTool` closes over the `server` reference (same pattern as the `ui.confirm` closure in `worker.ts`). The callback sends an `install_extension` command to the RPC server via a direct function call on the server object rather than over the wire — or, more simply, the tool handler directly calls the same internal logic that the RPC `install_extension` case calls, extracted into a shared helper.

**Preferred shape:** Extract the write + reload + respond logic from the RPC handler into a standalone `installExtension(name, source, options)` async function in a new `src/agent/install-extension.ts` module. Both the tool handler and the RPC command handler call this function. This avoids routing a tool call through the RPC wire layer.

---

## Testing

### Layer 1 — Unit tests (vitest, Node env)

**`tests/install-extension.test.ts`**

- `OPFSResourceLoader.reloadExtensions()` re-populates `_extensionsResult` with newly written bundles (mock `readFileSync` / `existsSync` / `readdirSync` to return a new file after the call).
- Name validation in the handler rejects names with spaces, slashes, dots, and other invalid characters.
- Handler returns a denial response when `requestUI` resolves with `ok: false`.
- Handler writes the bundle and calls `session.reload()` on approval.
- `createInstallExtensionTool` returns a tool whose execute function calls `requestInstall` and returns the correct string on success/failure.

### Layer 2 — Playwright E2E

**`tests/e2e/install-extension.spec.ts`**

- Drive the app with `PIDROID_MOCK_LLM=1`. Inject a mock LLM response that calls the `install_extension` tool with a minimal valid CJS bundle (e.g., `module.exports = (pi) => { pi.registerCommand("test-cmd", () => {}) }`).
- Assert that the `ApprovalSheet` (or new approval dialog) is rendered.
- Click Allow once. Assert the tool execution ends with success.
- Assert the new command appears in the next `get_commands` response.
- Repeat with Deny. Assert the tool execution ends with the denial error string and the extension is NOT in `get_commands`.

### Layer 3 — Android emulator

**`tests/android/install-extension.spec.ts`**

This is required because:
- `writeFileSync` (OPFS sync path) only works correctly on the real Android WebView's OPFS implementation.
- `session.reload()` re-runs `loadExtensionFromFactory` which uses `new Function` (CSP-sensitive on Android).
- The MessagePort-based approval UI round-trip needs real Tauri IPC plumbing.

Tests:
- Install a minimal extension via the tool (mock LLM, allow on the approval sheet). Assert the tool command becomes available.
- Install the same extension name twice. Assert the second install overwrites the first (no duplicate in `get_commands`).
- Denial path: assert OPFS file is NOT written after denial.
- Worker restart after install: assert the extension survives a worker restart (OPFS persistence).

Run with `npm run test:android` (or `test:android:bash` does not apply here since this feature does not touch the bash tool).

### Layer 4 — Journey test

**`tests/e2e/install-extension-journey.spec.ts`**

The install flow spans agent running (Chat tab) and command list (visible in the editor's autocomplete or a Settings/Commands tab). Write a journey spec:
1. Agent installs an extension (via tool, mock LLM).
2. User approves.
3. User navigates away and back to Chat tab.
4. Assert new slash command is visible in command list (verifying `get_commands` reflects the live extension runner).

---

## Open questions

1. **`approval_grant` with empty token.** Does `invoke("approval_grant", { token: "" })` in Rust succeed silently, succeed as a no-op, or throw? Check `approval_policy.rs` before implementing task 3. If it throws, adopt Option B (new `ExtensionUIMethod`) in task 6.

2. **`session.reload()` mid-session safety.** Is it safe to call `AgentSession.reload()` while the session is idle (between turns)? Does it interrupt any pending state (e.g., compaction, retry)? Review the upstream implementation before adding the call. Add a guard in the handler that rejects `install_extension` commands while a turn is in progress if `reload()` is not safe to call concurrently.

3. **Extension already active in current turn.** If the agent installs an extension and then immediately calls a command from that extension in the same turn, will the command be available? `session.reload()` is async and may not be visible to the current turn's tool registry. Document the limitation (extension commands become available on the next prompt) and return a clear message from the tool if needed.

4. **Source size limit.** Should the tool enforce a maximum source size (e.g. 512 KB) to prevent OPFS quota issues? OPFS quotas are per-origin; a very large bundle would not cause a crash, but it is worth considering. Decide at implementation time.

5. **Built-in vs user-installed conflict.** If the agent installs an extension with the same stem as a built-in extension (e.g., `mobile-defaults`), the OPFS bundle takes precedence on next worker restart but the in-memory built-in remains active for the current session. Document this and optionally warn in the tool response.
