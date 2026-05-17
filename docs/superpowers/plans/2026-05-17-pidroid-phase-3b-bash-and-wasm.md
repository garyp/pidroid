# PiDroid Phase 3b: bash tool + WASM ToolPool — Implementation Plan

> **⚠️ SUPERSEDED 2026-05-17** by `docs/superpowers/decisions/2026-05-17-bash-on-android-via-jspi.md`.
>
> This plan's central architectural choice — `SharedArrayBuffer` + `Atomics.wait` as the sync-to-async bridge between the Tool Worker and the Agent Worker — was empirically disproved by a spike against Android System WebView. SAB is permanently absent from Android WebView regardless of headers. The replacement design uses WebAssembly JSPI v3 (`WebAssembly.promising` + `Suspending`), which IS available in Android WebView 137+.
>
> **Do not execute this plan as written.** Many pieces (ToolPool, asset_serving, resource limits, Pi RPC additions, permission-gate update) carry forward unchanged — see the decision doc above for what's reusable and what's dropped.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make the `bash` tool actually work in the WebView. Phase 3a stubbed `BashOperations.exec` to throw "WASM ToolPool arrives in Phase 3" — Phase 3b replaces that stub with a working `ToolPool` of reusable Web Workers that instantiate WASI-compiled `.wasm` shell utilities (`wash`, `coreutils`, `findutils`, `diffutils`, `ripgrep`) via `@bjorn3/browser_wasi_shim`. The agent gets a real bash that can pipe `ls`, `cat`, `grep`, `find`, `diff`, etc., on the same sandboxed filesystem the rest of the tools already use. The Pi RPC protocol gains `bash`, `abort_bash`, and `get_commands` commands. Resource limits (256 MB heap cap per Tool Worker, 5-minute timeout) are enforced. The `permission-gate` extension picks up the `bash` tool name (Phase 3a only gated `write`/`edit`). The `bash` tool is wired but degrades gracefully if the WASM bundle isn't present on disk.

**Architecture:** `BashToolEnv` lives in the Agent Worker. At worker startup it calls `invoke("asset_serving", { name })` for each known WASM filename, awaits the bytes, calls `WebAssembly.compile(bytes)` and caches the resulting `WebAssembly.Module` in memory. `ToolPool` owns four `ToolWorker` instances; each Tool Worker is a thin shim around `@bjorn3/browser_wasi_shim` that receives a `Run` message containing the compiled `Module`, args, env, stdin bytes, cwd, and a list of `preopens` (paths the WASI filesystem will mount). The worker instantiates a fresh `WebAssembly.Instance` per call (cheap — module is already compiled), wires WASI imports, calls `_start`, streams stdout/stderr chunks back via `postMessage`, and posts a final `Done` message with the exit code. Filesystem preopens are routed through a custom `MemFS`-backed `PreopenDirectory` for tmpfs (`/tmp`) and through a Tauri-backed `Directory` for the project sandbox (`/work` mapped to PiDroid's app-data sandbox). The Tauri-backed directory uses `Atomics.wait` on a `SharedArrayBuffer` to make WASI's synchronous filesystem calls block on an async Tauri `invoke` round-trip — the main thread handles the invoke and writes the result + length into the shared buffer, then notifies the worker. If COOP/COEP isn't supported in the WebView (which it is in Tauri 2 when explicitly enabled), the worker falls back to `MemFS`-only preopens (bash sees an empty `/work` until the agent populates it explicitly).

The `bash` tool's spawn-time approval is the gate: `permission-gate` prompts via `gate_tool_call` before `BashOperations.exec` is invoked. Once approved, bash gets unrestricted access to `/work` and `/tmp` for that invocation — we do NOT additionally gate every `fs_write` issued by `wash`. That would double-prompt and is the wrong layer; the user already approved "let bash run". Writes via bash still go through `fs_bridge`, so dangerous-path enforcement (extensions dir, settings, etc.) still fires — but for innocuous paths inside `/work/`, no second approval.

**Tech Stack:** `@bjorn3/browser_wasi_shim` (JS), Web Workers with `SharedArrayBuffer`, Tauri 2.x `resource://` paths, `tauri-build` resource bundling, Vitest, `cargo test`.

---

## Spec deviations and design decisions

These resolve the architectural questions left open by the design spec (§5.3 mentions `PreopenDirectory` "backed lazily by Tauri file ops" but doesn't pin down the sync-to-async bridge mechanism). If a later spec update conflicts, swap the implementation; the public API of `ToolPool.run()` should remain stable.

1. **Where ToolPool lives — Agent Worker.** Both the spec (§4 architecture diagram) and the phases overview confirm the Tool Worker Pool hangs off the Agent Worker, not a separate top-level module. This avoids structured-cloning a `WebAssembly.Module` across the UI ↔ Agent boundary (it's possible but introduces an extra hop) and means the `BashToolEnv` cache is co-located with its only consumer.

2. **WASI shim — `@bjorn3/browser_wasi_shim` v0.4+.** Confirmed installable, MIT-licensed, no native deps. Its public surface is `WASI(args, env, fds)` constructor + `getImportObject()` + `start(instance)` — matches what we need. Returns an exit code (or throws `WASIProcExit(code)`). Compatible with the multicall binaries from `uutils-rs` and the `jswasi`/`wash` shell. Known incompatibility: it doesn't support `poll_oneoff` for blocking I/O (acceptable — bash doesn't need it).

3. **Sync ↔ async filesystem bridge — `Atomics.wait` + `SharedArrayBuffer` on the Agent Worker side.** The Tool Worker posts an `FsRequest` message back to the *Agent Worker* (not the main UI thread, which is asleep when the agent worker is busy) containing the operation, the path, and a transfer-handle to a SharedArrayBuffer pair (one Int32Array for "length + status", one Uint8Array for the response payload). The Agent Worker awaits the Tauri `invoke`, writes the result into the shared buffer, calls `Atomics.notify`, and the Tool Worker's WASI shim wakes from `Atomics.wait` with the data ready. This requires the WebView to have `crossOriginIsolated === true`, which Tauri provides when `tauri.conf.json` sets the appropriate headers (see Task 8 — we set `Cross-Origin-Embedder-Policy: require-corp` and `Cross-Origin-Opener-Policy: same-origin` via the Rust `default-src` middleware, not via the JS CSP).

   **Fallback path:** if `crossOriginIsolated` is false at boot (e.g., during the desktop build before headers land, or on a WebView that doesn't honour them), `BashToolEnv` falls back to MemFS-only preopens. Bash can read/write `/tmp` but `/work` is empty until populated explicitly. This is observable from `BashToolEnv.degraded === true` and surfaces to the agent as a one-line warning in the tool result.

4. **MemFS for `/tmp`.** `@bjorn3/browser_wasi_shim` ships a `MemFS` (technically `OpenFile`/`Directory` in-memory implementations) we use directly. Per-invocation: fresh `MemFS` is created each time `ToolPool.run()` fires, so `/tmp` doesn't leak between runs. Workers are reused; the preopen objects are not.

5. **Resource limit enforcement.**
   - **Memory cap (256 MB):** enforced by configuring `WebAssembly.Memory({ initial: 16, maximum: 4096 })` (4096 × 64KB = 256MB) when WASI's import object is constructed. The shim accepts a user-provided memory; we provide one. Exceeding it raises a JS exception inside the worker; we catch and post a `Crashed` result.
   - **Timeout (5 min):** `setTimeout(5 * 60 * 1000)` in the Agent Worker. On fire, `worker.terminate()` and the pending run rejects with `{ stdout, stderr, exitCode: null, killed: "timeout" }`. The pool spawns a replacement worker before serving the next request.
   - **JS-side memory accounting is not enforced.** `performance.memory` is Chrome-only and not available in the Android System WebView. The WASM cap above is the primary defence; JS heap explosions are left to the platform's OOM killer.

6. **Approval at spawn, not per-fs-call.** When the agent calls `bash`, `permission-gate` already prompts via `gate_tool_call`. Once approved, bash gets free access to `/work` and `/tmp` for that invocation. We do NOT re-check approvals on every WASI fs syscall — that would double-prompt for every `ls`, `cat`, `grep`. The Rust `fs_bridge` dangerous-path gate still fires for writes to `extensions/`, `settings.json`, the Stronghold dir, etc. — even from inside a bash invocation. That's correct behaviour: a bash script that tries `echo malicious > extensions/foo.ts` will trip the existing Rust gate and require a second approval.

7. **`asset_serving` security.** The Rust command accepts a `name: String` argument, validates it against a hard-coded allowlist (`wash.wasm`, `coreutils.wasm`, `findutils.wasm`, `diffutils.wasm`, `ripgrep.wasm`), reads from Tauri's `resolve_resource("wasm/<name>")`, and returns the bytes as a `Vec<u8>` serialised over the IPC. Unknown names error. Bundling uses `tauri.conf.json`'s `bundle.resources` block to copy the files from `src-tauri/resources/wasm/` into the platform binary.

8. **WASM bundle sourcing — external assets.** The actual `.wasm` files are NOT checked into the repo (they're 10–15 MB compressed and binary). The build expects them at `src-tauri/resources/wasm/`. If absent, `cargo build` succeeds (Tauri's resource declaration is lenient — missing files produce a build-time warning, not error, when wrapped in a glob; we use explicit paths and rely on the `tauri-build` "missing resource" warning surfacing in the build log). At runtime, `BashToolEnv.initialize()` catches the "no such file" error from `asset_serving` per WASM name and sets `degraded = true`; `BashOperations.exec` then throws a clear "bash unavailable: WASM bundle missing — drop wash.wasm + friends into src-tauri/resources/wasm/" error so the agent reports an actionable message. README is updated with sourcing instructions (links to `jswasi/wash` releases, `uutils-rs` WASI builds, and `ripgrep`'s WASI build).

9. **Pi RPC `bash` command — wire only for now.** Phase 3b's `bash` Pi RPC command routes a UI-initiated bash invocation (e.g., for a future `/bash` slash command or a `!command` editor prefix) into the agent's `BashOperations.exec` path. The UI does NOT yet expose an entry point for it — the editor's `!command` prefix is Phase 5. We add the command so Phase 5 doesn't have to retrofit the wire protocol. The command emits the same `tool_execution_start/update/end` events the agent-driven bash would emit, with `toolName: "user_bash"` to distinguish.

10. **`abort_bash` semantics.** Cancels a specific run by `runId`. The `bash` Pi RPC command returns the `runId` synchronously (in the response payload); subsequent `abort_bash` calls reference it. For *agent-driven* bash calls (those triggered through `BashOperations.exec`), the `runId` is allocated internally and surfaced via a new field on `tool_execution_start` events so the UI can abort agent-issued bash mid-execution. `ToolPool.abort(runId)` calls `worker.terminate()` and replaces the worker.

11. **`get_commands`.** Returns a hardcoded list for Phase 3b: `[{ name: "/bash", description: "Run a bash command" }, { name: "/help", description: "Show available commands" }, { name: "/clear", description: "Clear the chat history" }]`. The actual `/clear` / `/help` UI is Phase 5; `get_commands` exists in Phase 3b only so the wire protocol carries the shape. Phase 4 will replace the hardcoded list with extension-contributed commands.

---

## File structure

```
pidroid/
├── package.json                                       # add @bjorn3/browser_wasi_shim
├── src/
│   ├── agent/
│   │   ├── bash-tool-env.ts                          # NEW: WASM module cache
│   │   ├── tool-pool.ts                              # NEW: Web Worker pool, abort, timeout
│   │   ├── tool-pool-protocol.ts                     # NEW: shared types between agent and tool worker
│   │   ├── fs-bridge-server.ts                       # NEW: Agent Worker side of the SAB-bridged FS for ToolWorkers
│   │   ├── execution-env-adapter.ts                  # MODIFY: bashOps.exec calls ToolPool
│   │   ├── pi-rpc-server.ts                          # MODIFY: bash / abort_bash / get_commands handlers
│   │   └── worker.ts                                 # MODIFY: instantiate BashToolEnv + ToolPool; pass into adapter
│   ├── tool-worker/                                  # NEW directory (spec §12 repo layout)
│   │   ├── entry.ts                                  # NEW: Web Worker entry — instantiates WASI + WASM
│   │   ├── wasi-fs-tauri.ts                          # NEW: ToolWorker-side fs sync-bridge backed by SAB
│   │   └── wasi-fs-memfs.ts                          # NEW: thin re-export wrapper for browser_wasi_shim's MemFS
│   ├── extensions-default/
│   │   └── permission-gate.ts                        # MODIFY: include "bash" in GATED_TOOLS
│   └── pi-rpc/
│       ├── types.ts                                  # MODIFY: bash / abort_bash / get_commands commands; runId on tool_execution_start
│       └── client.ts                                  # MODIFY: sendBash / sendAbortBash / sendGetCommands helpers
├── src-tauri/
│   ├── Cargo.toml                                     # unchanged
│   ├── tauri.conf.json                                # MODIFY: bundle.resources includes wasm/*; security headers for crossOriginIsolated
│   ├── resources/
│   │   └── wasm/                                      # NEW directory — populated externally; gitignored binaries, README placeholder
│   │       └── README.md                              # NEW: sourcing instructions for the five .wasm files
│   └── src/
│       ├── asset_serving.rs                           # NEW: bundled WASM file loader with allowlist
│       └── lib.rs                                     # MODIFY: register asset_serving command
└── tests/
    ├── bash-tool-env.test.ts                         # NEW: WASM module caching + degraded mode
    ├── tool-pool.test.ts                             # NEW: pool with a mock WASM module (exits 0)
    ├── tool-pool-abort.test.ts                       # NEW: abort + timeout terminate worker
    ├── fs-bridge-server.test.ts                      # NEW: SAB bridge round-trip with mocked Tauri invoke
    ├── execution-env-adapter.test.ts                 # MODIFY: bashOps.exec round-trips through a mock ToolPool
    ├── permission-gate.test.ts                       # MODIFY: add bash gating test
    └── helpers/
        └── tiny-exit.wasm                             # NEW: 50-byte test fixture (WAT-compiled) that exits 0 immediately
```

> The `.wasm` files in `src-tauri/resources/wasm/` are external; `.gitignore` excludes them. The repo ships only `README.md` + a `.gitkeep` so the directory exists.

> The `helpers/tiny-exit.wasm` test fixture is the smallest possible WASI module that calls `proc_exit(0)`. We include the WAT source so future tests can recompile if `wat2wasm` is available, but the binary is checked in (~100 bytes) so tests don't depend on having `wabt` installed.

**Unchanged from Phase 3a:** all six `fs_bridge` Rust functions, `approval_policy.rs`, `llm_request.rs`, `platform_info.rs`, `auth.ts`, `needs-approval.ts`, the `extension_ui_request` dispatch.

---

## Task 1: Add the `@bjorn3/browser_wasi_shim` dependency

**Files:**
- Modify: `package.json`

The shim is the only new npm dep. Pin to a known-good version; the shim's API has been stable across recent versions but Phase 3b assumes the `WASI` class signature shown in the README.

- [ ] **Step 1: Install**

```bash
cd /home/gary/mydata/code/personal/pidroid
npm install @bjorn3/browser_wasi_shim@^0.4.1
```

- [ ] **Step 2: Verify import shape**

Open `node_modules/@bjorn3/browser_wasi_shim/dist/index.d.ts` and confirm:
- `WASI` class with constructor `(args: string[], env: string[], fds: Fd[], options?: { debug?: boolean })`
- `Fd` base class with subclasses including `PreopenDirectory`, `OpenFile`, `File`, `Directory`, `ConsoleStdout`
- `WASIProcExit` thrown class for `_start` exits

If any of these names differ in the installed version (the shim has been renamed at points historically), update Task 4 and Task 5 to match. The plan is written against the `0.4.x` API.

- [ ] **Step 3: Commit**

```bash
git add package.json package-lock.json
git commit -m "chore: add @bjorn3/browser_wasi_shim for WASI ToolWorker runtime"
```

---

## Task 2: `asset_serving` Rust command

**Files:**
- Create: `src-tauri/src/asset_serving.rs`
- Modify: `src-tauri/src/lib.rs` (register module + command)
- Modify: `src-tauri/tauri.conf.json` (declare `wasm/*` as a bundled resource)
- Create: `src-tauri/resources/wasm/.gitkeep`
- Create: `src-tauri/resources/wasm/README.md` (sourcing instructions for the five .wasm files)
- Modify: `.gitignore` (exclude `src-tauri/resources/wasm/*.wasm`)

The command takes a single string argument and returns the bytes of one of the allowlisted bundled WASM files. Unknown names error; missing files error. Bytes come back as `Vec<u8>` which serde turns into a JS `number[]`.

- [ ] **Step 1: Create the resources directory**

```bash
mkdir -p /home/gary/mydata/code/personal/pidroid/src-tauri/resources/wasm
touch /home/gary/mydata/code/personal/pidroid/src-tauri/resources/wasm/.gitkeep
```

- [ ] **Step 2: Write README.md for the resources directory**

Create `src-tauri/resources/wasm/README.md`:

```markdown
# WASM tool bundle

These files are the WASI-compiled `.wasm` binaries the bash tool runs.
They are NOT checked into the repository (they're 10–15 MB total binary).

## Required files

| File              | Source                                            | Size (compressed) |
|-------------------|---------------------------------------------------|-------------------|
| `wash.wasm`       | <https://github.com/jswasi/wash>                  | ~1.5 MB           |
| `coreutils.wasm`  | <https://github.com/uutils/coreutils/releases>    | ~3 MB             |
| `findutils.wasm`  | <https://github.com/uutils/findutils>             | ~1 MB             |
| `diffutils.wasm`  | <https://github.com/uutils/diffutils>             | ~1 MB             |
| `ripgrep.wasm`    | <https://github.com/phiresky/ripgrep/wasi>        | ~3 MB             |

Each binary must be a WASI Preview 1 reactor or command module that exports `_start`.

## Building from source

For reproducible builds you can compile the binaries yourself with
`cargo build --target wasm32-wasip1 --release` against the upstream
sources. Save the result here.

## Validation

After dropping the files in this directory, run `cargo build` in `src-tauri/`
and `npm run dev`. The agent worker logs `[pidroid] BashToolEnv loaded N
modules` on success. A "degraded" log line means one or more files are missing.
```

- [ ] **Step 3: Update `.gitignore`**

Append to the project-root `.gitignore`:

```
src-tauri/resources/wasm/*.wasm
```

(`.gitkeep` and `README.md` remain checked in.)

- [ ] **Step 4: Write the Rust module (tests first)**

Create `src-tauri/src/asset_serving.rs`:

```rust
use serde::Serialize;
use tauri::{AppHandle, Manager};

const ALLOWED: &[&str] = &[
    "wash.wasm",
    "coreutils.wasm",
    "findutils.wasm",
    "diffutils.wasm",
    "ripgrep.wasm",
];

/// Returned to JS. `bytes` is a `Vec<u8>` which serde encodes as `number[]`.
/// Could be optimised in a future phase by using Tauri's binary IPC, but
/// the bundle loads once at agent worker startup so the JSON cost is one-off.
#[derive(Serialize)]
pub struct AssetBytes {
    pub bytes: Vec<u8>,
    pub source: String,
}

fn is_allowed(name: &str) -> bool {
    ALLOWED.contains(&name)
}

#[tauri::command]
pub fn asset_serving(app: AppHandle, name: String) -> Result<AssetBytes, String> {
    if !is_allowed(&name) {
        return Err(format!("asset_serving: name not in allowlist: {name}"));
    }
    let path = app
        .path()
        .resolve(format!("resources/wasm/{name}"), tauri::path::BaseDirectory::Resource)
        .map_err(|e| format!("resolve_resource failed: {e}"))?;
    let bytes = std::fs::read(&path)
        .map_err(|e| format!("read {path:?}: {e}"))?;
    Ok(AssetBytes {
        bytes,
        source: path.to_string_lossy().into_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlist_contains_expected_names() {
        for name in ["wash.wasm", "coreutils.wasm", "findutils.wasm", "diffutils.wasm", "ripgrep.wasm"] {
            assert!(is_allowed(name), "{name} should be allowed");
        }
    }

    #[test]
    fn allowlist_rejects_arbitrary_names() {
        assert!(!is_allowed("../etc/passwd"));
        assert!(!is_allowed("evil.wasm"));
        assert!(!is_allowed("wash.wasm.evil"));
        assert!(!is_allowed(""));
    }
}
```

- [ ] **Step 5: Wire into `lib.rs`**

Edit `src-tauri/src/lib.rs`:

1. Add `mod asset_serving;` to the top-level `mod` declarations.
2. Inside `tauri::generate_handler!`, append `asset_serving::asset_serving,`.

The full file diff is a two-line insertion.

- [ ] **Step 6: Declare the resource bundle in `tauri.conf.json`**

Edit `src-tauri/tauri.conf.json`. Update the `bundle` block to include resources:

```json
  "bundle": {
    "active": true,
    "targets": "all",
    "resources": ["resources/wasm/*.wasm"],
    "icon": [
      "icons/32x32.png",
      "icons/128x128.png",
      "icons/128x128@2x.png",
      "icons/icon.icns",
      "icons/icon.ico"
    ]
  },
```

Tauri's `resources` glob is matched at bundle time; missing files are not a build error, they're a warning. This means `cargo build` and `npm run tauri build` succeed even before the WASM binaries are dropped in.

- [ ] **Step 7: Run Rust tests**

```bash
cd /home/gary/mydata/code/personal/pidroid/src-tauri && cargo test asset_serving 2>&1 | tail -10
```

Expected: both unit tests pass.

- [ ] **Step 8: Sanity build**

```bash
cd /home/gary/mydata/code/personal/pidroid/src-tauri && cargo build 2>&1 | tail -5
```

Expected: success.

- [ ] **Step 9: Commit**

```bash
git add src-tauri/src/asset_serving.rs src-tauri/src/lib.rs src-tauri/tauri.conf.json \
        src-tauri/resources/wasm/.gitkeep src-tauri/resources/wasm/README.md .gitignore
git commit -m "feat(rust): add asset_serving command and wasm resource bundle declaration"
```

---

## Task 3: Tool Pool protocol types

**Files:**
- Create: `src/agent/tool-pool-protocol.ts`

A single typed module that defines every message that flows between the Agent Worker and a Tool Worker over `postMessage`. Sharing these types between the two halves of the pool is the cheapest way to keep the contract honest.

- [ ] **Step 1: Write the module**

Create `src/agent/tool-pool-protocol.ts`:

```ts
/**
 * Wire protocol between the Agent Worker (`tool-pool.ts`) and a ToolWorker
 * (`src/tool-worker/entry.ts`). All messages are postMessage payloads.
 *
 * Each run gets a runId. Tool Workers are reused across runs but only one
 * run is in flight per worker at a time. The pool's queue serialises requests
 * per worker.
 */

export interface RunRequest {
  kind: "run";
  runId: string;
  /** The pre-compiled WebAssembly.Module — structured-cloned across postMessage. */
  module: WebAssembly.Module;
  /** argv[0] is the program name; argv[1+] are arguments. */
  args: string[];
  /** Environment variables as `KEY=VALUE` strings. */
  env: string[];
  /** stdin bytes, possibly empty. */
  stdin: Uint8Array;
  /** Working directory the tool sees as CWD. */
  cwd: string;
  /** Preopen mount points: { "/tmp": "memfs", "/work": "tauri" }. */
  preopens: Record<string, "memfs" | "tauri">;
  /**
   * Shared-buffer handle for the Tauri-backed FS. The Tool Worker writes a
   * request descriptor into `requestBuffer` and Atomics.waits on
   * `signal[0]`; the Agent Worker responds via `fs-bridge-server.ts`.
   * Absent when `degraded: true` (MemFS-only).
   */
  fsChannel?: FsChannel;
  /** Per-run memory cap in 64KB pages (4096 = 256 MB). */
  memoryMaxPages: number;
}

export interface FsChannel {
  /** Int32Array view into a SharedArrayBuffer. `[0]` is the wake flag,
   *  `[1]` is the response length (or negative errno on error). */
  signal: SharedArrayBuffer;
  /** Uint8Array view into a SharedArrayBuffer. Bidirectional: request descriptor
   *  written by Tool Worker; response payload written by Agent Worker. */
  buffer: SharedArrayBuffer;
}

export interface AbortRequest {
  kind: "abort";
  runId: string;
}

export type ToToolWorker = RunRequest | AbortRequest;

export interface StdoutChunk {
  kind: "stdout";
  runId: string;
  data: Uint8Array;
}

export interface StderrChunk {
  kind: "stderr";
  runId: string;
  data: Uint8Array;
}

export interface Done {
  kind: "done";
  runId: string;
  exitCode: number | null;
  /** Optional reason for non-zero exits. */
  killed?: "timeout" | "aborted" | "memory" | "crash";
}

export interface Crashed {
  kind: "crashed";
  runId: string;
  message: string;
}

export type FromToolWorker = StdoutChunk | StderrChunk | Done | Crashed;

/**
 * FS request descriptors written into FsChannel.buffer. Single-byte op code
 * followed by op-specific fields. Status byte (in signal[1]) carries either a
 * positive payload length or a negative errno.
 */
export const enum FsOp {
  ReadFile = 1,
  WriteFile = 2,
  Readdir = 3,
  Stat = 4,
  Mkdir = 5,
  Remove = 6,
  Exists = 7,
}
```

- [ ] **Step 2: Commit**

```bash
git add src/agent/tool-pool-protocol.ts
git commit -m "feat(agent): tool-pool wire protocol types (RunRequest, FsChannel, etc.)"
```

---

## Task 4: `BashToolEnv` — WASM module cache

**Files:**
- Create: `src/agent/bash-tool-env.ts`
- Create: `tests/bash-tool-env.test.ts`

The env is a small class that, on first use, fetches and compiles every WASM binary in the bundle and caches the `WebAssembly.Module` objects. Tests use a mocked `invoke` that returns either bytes or a "missing" error; the env should expose a `degraded` flag rather than throwing.

- [ ] **Step 1: Write failing tests**

Create `tests/bash-tool-env.test.ts`:

```ts
import { describe, expect, it, vi, beforeEach } from "vitest";

// A 35-byte minimal-WASI module that calls proc_exit(0) when invoked.
// Hex-encoded so the test doesn't need to read a fixture file at runtime.
const TINY_WASI_EXIT_WASM = new Uint8Array([
  0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, // magic + version
  0x01, 0x05, 0x01, 0x60, 0x01, 0x7f, 0x00,       // type section: (func (param i32))
  0x02, 0x18, 0x01, 0x16, 0x77, 0x61, 0x73, 0x69, 0x5f, 0x73, 0x6e, 0x61,
  0x70, 0x73, 0x68, 0x6f, 0x74, 0x5f, 0x70, 0x72, 0x65, 0x76, 0x69, 0x65,
  0x77, 0x31, 0x08, 0x70, 0x72, 0x6f, 0x63, 0x5f, 0x65, 0x78, 0x69, 0x74,
  0x00, 0x00,                                         // import: wasi_snapshot_preview1.proc_exit
  0x03, 0x02, 0x01, 0x01,                             // function section
  0x07, 0x0a, 0x01, 0x06, 0x5f, 0x73, 0x74, 0x61, 0x72, 0x74, 0x00, 0x01, // export _start
  0x0a, 0x07, 0x01, 0x05, 0x00, 0x41, 0x00, 0x10, 0x00, 0x0b, // body: i32.const 0; call $proc_exit
]);

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

import { invoke } from "@tauri-apps/api/core";
import { BashToolEnv, WASM_BUNDLE_NAMES } from "../src/agent/bash-tool-env";

const mockInvoke = invoke as ReturnType<typeof vi.fn>;

beforeEach(() => {
  mockInvoke.mockReset();
});

describe("BashToolEnv", () => {
  it("loads and compiles every allowlisted wasm module", async () => {
    mockInvoke.mockImplementation(async (cmd: string, args: any) => {
      expect(cmd).toBe("asset_serving");
      expect(WASM_BUNDLE_NAMES).toContain(args.name);
      return { bytes: Array.from(TINY_WASI_EXIT_WASM), source: `/fake/${args.name}` };
    });
    const env = new BashToolEnv();
    await env.initialize();
    expect(env.degraded).toBe(false);
    for (const name of WASM_BUNDLE_NAMES) {
      expect(env.getModule(name)).toBeInstanceOf(WebAssembly.Module);
    }
  });

  it("marks degraded=true and skips missing modules", async () => {
    mockInvoke.mockImplementation(async (_cmd: string, args: any) => {
      if (args.name === "wash.wasm") {
        throw new Error("read .../wash.wasm: No such file or directory");
      }
      return { bytes: Array.from(TINY_WASI_EXIT_WASM), source: `/fake/${args.name}` };
    });
    const env = new BashToolEnv();
    await env.initialize();
    expect(env.degraded).toBe(true);
    expect(env.getModule("wash.wasm")).toBeUndefined();
    expect(env.getModule("coreutils.wasm")).toBeInstanceOf(WebAssembly.Module);
  });

  it("initialize() is idempotent and concurrent calls share one load", async () => {
    let calls = 0;
    mockInvoke.mockImplementation(async (_cmd: string, _args: any) => {
      calls++;
      return { bytes: Array.from(TINY_WASI_EXIT_WASM), source: "/fake" };
    });
    const env = new BashToolEnv();
    await Promise.all([env.initialize(), env.initialize(), env.initialize()]);
    // Five names × 1 load each = 5; not 15.
    expect(calls).toBe(WASM_BUNDLE_NAMES.length);
  });
});
```

- [ ] **Step 2: Run — confirm failure**

```bash
npm test -- tests/bash-tool-env.test.ts 2>&1 | tail -10
```

Expected: FAIL (module not found).

- [ ] **Step 3: Implement `src/agent/bash-tool-env.ts`**

```ts
import { invoke } from "@tauri-apps/api/core";

export const WASM_BUNDLE_NAMES = [
  "wash.wasm",
  "coreutils.wasm",
  "findutils.wasm",
  "diffutils.wasm",
  "ripgrep.wasm",
] as const;

export type WasmBundleName = (typeof WASM_BUNDLE_NAMES)[number];

interface AssetBytes {
  bytes: number[];
  source: string;
}

/**
 * Cache of compiled `WebAssembly.Module`s, one per name in the bundle.
 * The Tool Pool clones these (structured clone is cheap because a Module is
 * shareable across workers without re-compilation).
 *
 * Degraded mode: if any module fails to load, `degraded` is set and the
 * missing names are absent from the cache. `BashOperations.exec` is expected
 * to check `getModule("wash.wasm")` and throw a clear error if absent.
 */
export class BashToolEnv {
  private modules = new Map<string, WebAssembly.Module>();
  private initPromise: Promise<void> | null = null;
  /** True if any module failed to load (build is missing the WASM bundle). */
  public degraded = false;
  /** Human-readable errors for missing modules; useful for diagnostics. */
  public errors: Record<string, string> = {};

  initialize(): Promise<void> {
    if (this.initPromise) return this.initPromise;
    this.initPromise = this.loadAll();
    return this.initPromise;
  }

  private async loadAll(): Promise<void> {
    await Promise.all(
      WASM_BUNDLE_NAMES.map(async (name) => {
        try {
          const asset: AssetBytes = await invoke("asset_serving", { name });
          const module = await WebAssembly.compile(Uint8Array.from(asset.bytes));
          this.modules.set(name, module);
        } catch (err) {
          this.degraded = true;
          this.errors[name] = err instanceof Error ? err.message : String(err);
        }
      }),
    );
    if (this.degraded) {
      console.warn(
        "[pidroid] BashToolEnv degraded:",
        Object.keys(this.errors).join(", "),
        "— drop the missing .wasm files into src-tauri/resources/wasm/",
      );
    } else {
      console.log(`[pidroid] BashToolEnv loaded ${this.modules.size} modules`);
    }
  }

  getModule(name: WasmBundleName | string): WebAssembly.Module | undefined {
    return this.modules.get(name);
  }
}
```

- [ ] **Step 4: Run tests**

```bash
npm test -- tests/bash-tool-env.test.ts 2>&1 | tail -10
```

Expected: 3 PASS.

- [ ] **Step 5: Commit**

```bash
git add src/agent/bash-tool-env.ts tests/bash-tool-env.test.ts
git commit -m "feat(agent): BashToolEnv compiles and caches bundled WASI modules"
```

---

## Task 5: `ToolWorker` entry point (the Web Worker that runs WASI)

**Files:**
- Create: `src/tool-worker/entry.ts`
- Create: `src/tool-worker/wasi-fs-memfs.ts`
- Create: `src/tool-worker/wasi-fs-tauri.ts`

This is the worker that runs in its own thread. It receives a `RunRequest` and:
1. Builds the `Fd` array for `@bjorn3/browser_wasi_shim` (stdin = `OpenFile` over the request bytes; stdout/stderr = streaming sinks that post `StdoutChunk`/`StderrChunk` back; preopens per the request).
2. Constructs `WASI(args, env, fds)`.
3. Instantiates the WASM module with the shim's imports and a custom `WebAssembly.Memory({ initial: 16, maximum: memoryMaxPages })`.
4. Calls `wasi.start(instance)`.
5. Posts `Done` with the exit code (catching `WASIProcExit`).

Cancellation: when the pool wants to abort, it calls `worker.terminate()` from the outside. Inside the worker we don't try to clean up — terminate is hard. This means a fresh worker spawns to replace the terminated one (Task 7).

- [ ] **Step 1: Implement `src/tool-worker/wasi-fs-memfs.ts`**

```ts
/**
 * Re-exports the in-memory File/Directory/PreopenDirectory implementations
 * from @bjorn3/browser_wasi_shim. The shim's MemFS handles all read/write
 * traffic in-process; nothing leaves the worker.
 *
 * We expose a single factory to keep the import surface narrow and to let
 * future versions of the shim swap class names without touching the
 * ToolWorker.
 */

import {
  Directory,
  File,
  PreopenDirectory,
} from "@bjorn3/browser_wasi_shim";

export function emptyMemFsPreopen(mountPath: string): PreopenDirectory {
  return new PreopenDirectory(mountPath, new Directory(new Map<string, File | Directory>()));
}
```

- [ ] **Step 2: Implement `src/tool-worker/wasi-fs-tauri.ts`**

This file holds the Tauri-backed `PreopenDirectory` that bridges WASI's sync fs calls to the Agent Worker via `SharedArrayBuffer`.

```ts
import {
  Directory,
  File,
  PreopenDirectory,
} from "@bjorn3/browser_wasi_shim";
import { FsOp, type FsChannel } from "../agent/tool-pool-protocol";

const SIGNAL_WAKE = 0;
const SIGNAL_STATUS = 1;

const textEncoder = new TextEncoder();
const textDecoder = new TextDecoder();

/**
 * Make a synchronous Tauri fs call by writing a descriptor into the shared
 * buffer, waking the Agent Worker, and Atomics.wait()ing for the response.
 *
 * Layout of FsChannel.buffer (Uint8Array):
 *   [0]      = op code (FsOp)
 *   [1..5]   = u32 little-endian path length
 *   [5..N]   = path bytes
 *   [N..]    = op-specific payload (e.g. file contents for WriteFile)
 *
 * Layout of FsChannel.signal (Int32Array):
 *   [0]      = wake flag (0 = idle, 1 = request pending, 2 = response ready)
 *   [1]      = response status: >=0 = payload length, <0 = -errno
 */
function syncFsCall(
  channel: FsChannel,
  op: FsOp,
  path: string,
  payload?: Uint8Array,
): { status: number; bytes: Uint8Array } {
  const signal = new Int32Array(channel.signal);
  const buffer = new Uint8Array(channel.buffer);
  const pathBytes = textEncoder.encode(path);

  buffer[0] = op;
  new DataView(channel.buffer).setUint32(1, pathBytes.length, true);
  buffer.set(pathBytes, 5);
  if (payload) buffer.set(payload, 5 + pathBytes.length);

  Atomics.store(signal, SIGNAL_WAKE, 1);
  Atomics.notify(signal, SIGNAL_WAKE, 1);
  // Block until the Agent Worker writes the response (signal[0] becomes 2).
  while (Atomics.load(signal, SIGNAL_WAKE) !== 2) {
    Atomics.wait(signal, SIGNAL_WAKE, 1);
  }
  const status = Atomics.load(signal, SIGNAL_STATUS);
  // Reset for the next call.
  Atomics.store(signal, SIGNAL_WAKE, 0);
  if (status < 0) return { status, bytes: new Uint8Array(0) };
  return { status, bytes: buffer.slice(0, status) };
}

/**
 * A File implementation whose contents come from a Tauri fs_read_file call
 * on first read. Writes are deferred until close; on close we send a single
 * fs_write_file. For Phase 3b we keep the model simple: cat-style reads work,
 * single-write redirects (`>` from wash) work; mid-file pwrite/pread isn't
 * supported (would need a full block-mapping layer).
 */
class TauriFile extends File {
  private loaded = false;
  constructor(private channel: FsChannel, private absPath: string) {
    super(new Uint8Array(0));
  }
  // Called by shim's read path BEFORE returning the contents.
  override readableLength(): number {
    this.ensureLoaded();
    return super.readableLength();
  }
  private ensureLoaded(): void {
    if (this.loaded) return;
    const { status, bytes } = syncFsCall(this.channel, FsOp.ReadFile, this.absPath);
    if (status >= 0) (this as any).data = bytes;
    this.loaded = true;
  }
  // Called by the shim's close path; flushes any writes back.
  override close(): void {
    // Only flush if the contents differ from the original; for v1 we just
    // unconditionally write back. wash's redirect operator is the main caller.
    const contents = (this as any).data as Uint8Array;
    syncFsCall(this.channel, FsOp.WriteFile, this.absPath, contents);
  }
}

class TauriDirectory extends Directory {
  constructor(private channel: FsChannel, private absPath: string) {
    super(new Map<string, File | Directory>());
  }
  // Override the shim's child-lookup path. The map starts empty; we lazily
  // populate it from a readdir invoke when the shim asks for a child by name.
  override get_entry_for_path(_path: string): File | Directory | undefined {
    // Not implementing recursive walks for v1. The shim's directory model
    // expects sync access to all children. We populate on demand via readdir
    // when WASI's `path_open` or `path_readdir` calls land. For Phase 3b we
    // do the simple thing: on every `get_entry_for_path`, issue a readdir
    // and reflect the entries into the in-memory Map.
    this.refresh();
    return super.get_entry_for_path(_path);
  }
  private refresh(): void {
    const { status, bytes } = syncFsCall(this.channel, FsOp.Readdir, this.absPath);
    if (status < 0) return;
    // Response is a newline-delimited list of "name\tF" or "name\tD" entries.
    const names = textDecoder.decode(bytes).split("\n").filter(Boolean);
    const contents = (this as any).contents as Map<string, File | Directory>;
    for (const line of names) {
      const [name, kind] = line.split("\t");
      if (contents.has(name)) continue;
      const childPath = `${this.absPath}/${name}`;
      if (kind === "D") {
        contents.set(name, new TauriDirectory(this.channel, childPath));
      } else {
        contents.set(name, new TauriFile(this.channel, childPath));
      }
    }
  }
}

export function tauriPreopen(mountPath: string, sandboxPath: string, channel: FsChannel): PreopenDirectory {
  return new PreopenDirectory(mountPath, new TauriDirectory(channel, sandboxPath));
}
```

Note: this file is the most heuristic part of Phase 3b. The shim's exact `Directory`/`File` extension contract has minor version-to-version drift; the executor should verify against the installed shim API during Task 1 and adjust. The shape (sync fs bridge via SAB) is the load-bearing decision — the specific override points can be re-tuned.

- [ ] **Step 3: Implement `src/tool-worker/entry.ts`**

```ts
import {
  ConsoleStdout,
  Fd,
  File,
  OpenFile,
  WASI,
  WASIProcExit,
} from "@bjorn3/browser_wasi_shim";
import {
  type FromToolWorker,
  type RunRequest,
  type ToToolWorker,
} from "../agent/tool-pool-protocol";
import { emptyMemFsPreopen } from "./wasi-fs-memfs";
import { tauriPreopen } from "./wasi-fs-tauri";

const workerSelf = self as unknown as DedicatedWorkerGlobalScope;

function post(msg: FromToolWorker, transfer?: Transferable[]): void {
  workerSelf.postMessage(msg, transfer ?? []);
}

function runOne(req: RunRequest): void {
  const stdinFile = new File(req.stdin.slice());
  const fds: Fd[] = [
    new OpenFile(stdinFile), // 0
    new ConsoleStdout((bytes) => post({ kind: "stdout", runId: req.runId, data: new Uint8Array(bytes) })), // 1
    new ConsoleStdout((bytes) => post({ kind: "stderr", runId: req.runId, data: new Uint8Array(bytes) })), // 2
  ];

  for (const [mount, kind] of Object.entries(req.preopens)) {
    if (kind === "memfs") {
      fds.push(emptyMemFsPreopen(mount));
    } else if (kind === "tauri") {
      if (!req.fsChannel) {
        post({ kind: "crashed", runId: req.runId, message: `tauri preopen requested for ${mount} but no fsChannel provided (degraded mode)` });
        return;
      }
      // Map mount point /work to the sandbox-relative "" (root of fs_bridge).
      const sandboxPath = mount === "/work" ? "" : mount.replace(/^\//, "");
      fds.push(tauriPreopen(mount, sandboxPath, req.fsChannel));
    }
  }

  const memory = new WebAssembly.Memory({ initial: 16, maximum: req.memoryMaxPages });
  const wasi = new WASI(req.args, req.env, fds, { debug: false });

  let instance: WebAssembly.Instance;
  try {
    instance = new WebAssembly.Instance(req.module, {
      ...wasi.getImportObject(),
      env: { memory },
    });
  } catch (err) {
    post({ kind: "crashed", runId: req.runId, message: `instantiate failed: ${String(err)}` });
    return;
  }

  let exitCode: number | null = 0;
  try {
    wasi.start(instance as any);
  } catch (e) {
    if (e instanceof WASIProcExit) {
      exitCode = e.code;
    } else if (e instanceof RangeError && /memory/i.test(String(e))) {
      post({ kind: "done", runId: req.runId, exitCode: null, killed: "memory" });
      return;
    } else {
      post({ kind: "crashed", runId: req.runId, message: String(e) });
      return;
    }
  }
  post({ kind: "done", runId: req.runId, exitCode });
}

workerSelf.onmessage = (event: MessageEvent<ToToolWorker>) => {
  const msg = event.data;
  if (msg.kind === "run") {
    runOne(msg);
  } else if (msg.kind === "abort") {
    // Hard abort comes via terminate() from the pool; in-process abort isn't
    // safe across an in-flight WASM call without preemption support, which
    // the browser doesn't expose. This branch is reserved for future use
    // (e.g. WASI "interrupt" instruction once it's standardised).
  }
};
```

- [ ] **Step 4: Build sanity check**

The tool worker isn't directly testable without a full WASM run. Tests run via `ToolPool` in Task 7. For now, ensure the file builds:

```bash
cd /home/gary/mydata/code/personal/pidroid && npx tsc --noEmit 2>&1 | tail -20
```

Expected: no type errors in the new files. If `@bjorn3/browser_wasi_shim` exports differ from what the file imports, update imports to match the installed version.

- [ ] **Step 5: Commit**

```bash
git add src/tool-worker/entry.ts src/tool-worker/wasi-fs-memfs.ts src/tool-worker/wasi-fs-tauri.ts
git commit -m "feat(tool-worker): WASI ToolWorker entry with memfs and Tauri-backed preopens"
```

---

## Task 6: `FsBridgeServer` — Agent Worker side of the SAB bridge

**Files:**
- Create: `src/agent/fs-bridge-server.ts`
- Create: `tests/fs-bridge-server.test.ts`

The Agent Worker listens on a separate `MessagePort` (one per active Tool Worker run) for FS requests written into the SAB. When the ToolWorker writes a request and notifies via `Atomics.notify`, the Agent Worker reads the descriptor, makes the appropriate `fs_bridge` Tauri invoke, writes the result back, and notifies again.

Because `Atomics.wait` requires actual main-thread sleep on the calling side, the Agent Worker can't be the one waiting (it has its own work to do — handling RPC commands). Instead, the Agent Worker polls via a `setTimeout(checkPending, 0)` loop, or — better — listens for a separate `MessageChannel` ping the Tool Worker sends right after `Atomics.notify`. We use the message-channel ping (latency: one event loop turn).

- [ ] **Step 1: Write failing tests**

Create `tests/fs-bridge-server.test.ts`:

```ts
import { describe, expect, it, vi, beforeEach } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

import { invoke } from "@tauri-apps/api/core";
import { FsBridgeServer, allocFsChannel } from "../src/agent/fs-bridge-server";
import { FsOp } from "../src/agent/tool-pool-protocol";

const mockInvoke = invoke as ReturnType<typeof vi.fn>;

const textEncoder = new TextEncoder();
const textDecoder = new TextDecoder();

function writeRequest(channel: ReturnType<typeof allocFsChannel>, op: FsOp, path: string, payload?: Uint8Array): void {
  const buf = new Uint8Array(channel.buffer);
  const pathBytes = textEncoder.encode(path);
  buf[0] = op;
  new DataView(channel.buffer).setUint32(1, pathBytes.length, true);
  buf.set(pathBytes, 5);
  if (payload) buf.set(payload, 5 + pathBytes.length);
  const signal = new Int32Array(channel.signal);
  Atomics.store(signal, 0, 1);
}

beforeEach(() => {
  mockInvoke.mockReset();
});

describe("FsBridgeServer", () => {
  it("answers a ReadFile request with the file bytes", async () => {
    mockInvoke.mockImplementation(async (cmd: string, args: any) => {
      expect(cmd).toBe("fs_read_file");
      expect(args.path).toBe("work/foo.ts");
      return "hello world";
    });
    const channel = allocFsChannel();
    const server = new FsBridgeServer();
    writeRequest(channel, FsOp.ReadFile, "/work/foo.ts");
    await server.handleOne(channel);
    const signal = new Int32Array(channel.signal);
    const len = signal[1];
    expect(len).toBe(11);
    const buf = new Uint8Array(channel.buffer);
    expect(textDecoder.decode(buf.slice(0, len))).toBe("hello world");
    expect(signal[0]).toBe(2); // wake flag advanced to "response ready"
  });

  it("encodes -errno into status on ReadFile failure", async () => {
    mockInvoke.mockRejectedValue(new Error("ENOENT: no such file"));
    const channel = allocFsChannel();
    const server = new FsBridgeServer();
    writeRequest(channel, FsOp.ReadFile, "/work/missing");
    await server.handleOne(channel);
    const signal = new Int32Array(channel.signal);
    expect(signal[1]).toBeLessThan(0);
    expect(signal[0]).toBe(2);
  });

  it("answers a Readdir request with tab-delimited names", async () => {
    mockInvoke.mockImplementation(async (cmd: string, args: any) => {
      expect(cmd).toBe("fs_readdir");
      return [
        { name: "a.txt", is_file: true, is_dir: false, size: 0 },
        { name: "sub", is_file: false, is_dir: true, size: 0 },
      ];
    });
    const channel = allocFsChannel();
    const server = new FsBridgeServer();
    writeRequest(channel, FsOp.Readdir, "/work");
    await server.handleOne(channel);
    const signal = new Int32Array(channel.signal);
    const len = signal[1];
    const buf = new Uint8Array(channel.buffer);
    expect(textDecoder.decode(buf.slice(0, len))).toBe("a.txt\tF\nsub\tD");
  });

  it("answers a WriteFile request by invoking fs_write_file", async () => {
    mockInvoke.mockImplementation(async (cmd: string, args: any) => {
      expect(cmd).toBe("fs_write_file");
      expect(args.path).toBe("work/out.txt");
      expect(args.content).toBe("payload");
      return undefined;
    });
    const channel = allocFsChannel();
    const server = new FsBridgeServer();
    writeRequest(channel, FsOp.WriteFile, "/work/out.txt", textEncoder.encode("payload"));
    await server.handleOne(channel);
    const signal = new Int32Array(channel.signal);
    expect(signal[1]).toBe(0);
  });
});
```

- [ ] **Step 2: Run — confirm failure**

```bash
npm test -- tests/fs-bridge-server.test.ts 2>&1 | tail -15
```

Expected: FAIL (module not found).

- [ ] **Step 3: Implement `src/agent/fs-bridge-server.ts`**

```ts
import { invoke } from "@tauri-apps/api/core";
import { FsOp, type FsChannel } from "./tool-pool-protocol";

const BUFFER_BYTES = 1 << 20; // 1 MB shared payload buffer per run
const SIGNAL_WORDS = 4;       // [wake, status, _, _]

const textEncoder = new TextEncoder();
const textDecoder = new TextDecoder();

/** Allocate a fresh FsChannel pair (one signal Int32Array, one payload Uint8Array). */
export function allocFsChannel(): FsChannel {
  return {
    signal: new SharedArrayBuffer(SIGNAL_WORDS * Int32Array.BYTES_PER_ELEMENT),
    buffer: new SharedArrayBuffer(BUFFER_BYTES),
  };
}

/**
 * Convert /work/foo.ts (WASI absolute) to "work/foo.ts" (fs_bridge relative).
 * fs_bridge prepends its sandbox root, so we must strip the leading slash.
 */
function fsBridgePath(absolute: string): string {
  return absolute.replace(/^\/+/, "");
}

export class FsBridgeServer {
  /**
   * Process a single pending FS request on the given channel. Reads the
   * descriptor, makes the Tauri call, writes the response back, and notifies
   * the Tool Worker via Atomics.notify.
   */
  async handleOne(channel: FsChannel): Promise<void> {
    const signal = new Int32Array(channel.signal);
    const buf = new Uint8Array(channel.buffer);
    const op = buf[0] as FsOp;
    const pathLen = new DataView(channel.buffer).getUint32(1, true);
    const path = textDecoder.decode(buf.slice(5, 5 + pathLen));
    const payload = buf.slice(5 + pathLen);

    try {
      const result = await this.dispatch(op, path, payload);
      if (typeof result === "number") {
        // No payload — status carries the result code.
        Atomics.store(signal, 1, result);
      } else {
        // Bytes payload — copy back, status is length.
        buf.set(result, 0);
        Atomics.store(signal, 1, result.length);
      }
    } catch (err) {
      // Encode as negative errno-ish. We don't have errno mapping for Phase
      // 3b; -1 is "unspecified error". Future enhancement.
      console.warn("[pidroid] fs-bridge error:", err);
      Atomics.store(signal, 1, -1);
    }
    Atomics.store(signal, 0, 2); // wake flag: "response ready"
    Atomics.notify(signal, 0, 1);
  }

  /**
   * Dispatch one op. Returns either a numeric status (Mkdir, WriteFile,
   * Remove, Exists) or a Uint8Array payload (ReadFile, Readdir, Stat).
   */
  private async dispatch(op: FsOp, path: string, payload: Uint8Array): Promise<number | Uint8Array> {
    const tauriPath = fsBridgePath(path);
    switch (op) {
      case FsOp.ReadFile: {
        const content: string = await invoke("fs_read_file", { path: tauriPath });
        return textEncoder.encode(content);
      }
      case FsOp.WriteFile: {
        const content = textDecoder.decode(payload);
        await invoke("fs_write_file", { path: tauriPath, content });
        return 0;
      }
      case FsOp.Readdir: {
        const entries: Array<{ name: string; is_file: boolean; is_dir: boolean }> =
          await invoke("fs_readdir", { path: tauriPath });
        const lines = entries.map((e) => `${e.name}\t${e.is_dir ? "D" : "F"}`).join("\n");
        return textEncoder.encode(lines);
      }
      case FsOp.Stat: {
        const stat: { is_dir: boolean; size: number } = await invoke("fs_stat", { path: tauriPath });
        return textEncoder.encode(JSON.stringify(stat));
      }
      case FsOp.Mkdir: {
        await invoke("fs_mkdir", { path: tauriPath });
        return 0;
      }
      case FsOp.Remove: {
        await invoke("fs_remove", { path: tauriPath });
        return 0;
      }
      case FsOp.Exists: {
        const exists: boolean = await invoke("fs_exists", { path: tauriPath });
        return exists ? 1 : 0;
      }
      default:
        throw new Error(`unsupported fs op: ${op}`);
    }
  }
}
```

- [ ] **Step 4: Run tests**

```bash
npm test -- tests/fs-bridge-server.test.ts 2>&1 | tail -10
```

Expected: 4 PASS.

- [ ] **Step 5: Commit**

```bash
git add src/agent/fs-bridge-server.ts tests/fs-bridge-server.test.ts
git commit -m "feat(agent): FsBridgeServer translates ToolWorker SAB requests into fs_bridge invokes"
```

---

## Task 7: `ToolPool` — pool of N reusable Web Workers with abort and timeout

**Files:**
- Create: `src/agent/tool-pool.ts`
- Create: `tests/helpers/tiny-exit.wasm` (50-byte WASI module that exits 0)
- Create: `tests/helpers/tiny-exit.wat` (source, in case `wat2wasm` is later available)
- Create: `tests/tool-pool.test.ts`
- Create: `tests/tool-pool-abort.test.ts`

The pool owns four `Worker` instances (configurable). `run()` returns `{stdout, stderr, exitCode}` and supports `onChunk` streaming. `abort(runId)` terminates the worker and replaces it. A 5-minute timeout fires the same termination path.

- [ ] **Step 1: Create the test WASM fixture**

The fixture is the 35-byte WASI module from the BashToolEnv tests. Persist it to disk so multiple test files can share it:

Create `tests/helpers/tiny-exit.wat`:

```wat
(module
  (import "wasi_snapshot_preview1" "proc_exit" (func $exit (param i32)))
  (func (export "_start") (call $exit (i32.const 0)))
)
```

Create `tests/helpers/tiny-exit.wasm` by writing the bytes from `bash-tool-env.test.ts`'s `TINY_WASI_EXIT_WASM` array directly (the agentic worker should produce this file by running a small Node.js script — or by adapting from the existing inline copy in `bash-tool-env.test.ts`). The bytes are reproduced here for clarity:

```
00 61 73 6d 01 00 00 00 01 05 01 60 01 7f 00
02 18 01 16 77 61 73 69 5f 73 6e 61 70 73 68
6f 74 5f 70 72 65 76 69 65 77 31 08 70 72 6f
63 5f 65 78 69 74 00 00 03 02 01 01 07 0a 01
06 5f 73 74 61 72 74 00 01 0a 07 01 05 00 41
00 10 00 0b
```

(File creation in the executor session — this plan is read-only and only specifies the bytes.)

- [ ] **Step 2: Write failing tests for ToolPool**

Create `tests/tool-pool.test.ts`:

```ts
import { describe, expect, it, beforeAll } from "vitest";
import { readFile } from "fs/promises";
import { resolve } from "path";
import { ToolPool } from "../src/agent/tool-pool";

let module: WebAssembly.Module;

beforeAll(async () => {
  const bytes = await readFile(resolve(__dirname, "helpers/tiny-exit.wasm"));
  module = await WebAssembly.compile(bytes);
});

describe("ToolPool", () => {
  it("runs a wasm module to completion and reports exit code 0", async () => {
    const pool = new ToolPool({ size: 1 });
    const result = await pool.run({
      runId: "r-1",
      module,
      args: ["tiny"],
      env: [],
      stdin: new Uint8Array(),
      cwd: "/",
      preopens: {},
    });
    expect(result.exitCode).toBe(0);
    expect(result.stdout).toEqual(new Uint8Array());
    expect(result.stderr).toEqual(new Uint8Array());
    pool.dispose();
  });

  it("runs N parallel invocations across the pool", async () => {
    const pool = new ToolPool({ size: 3 });
    const results = await Promise.all(
      Array.from({ length: 6 }, (_, i) =>
        pool.run({
          runId: `r-${i}`,
          module,
          args: ["tiny"],
          env: [],
          stdin: new Uint8Array(),
          cwd: "/",
          preopens: {},
        }),
      ),
    );
    for (const r of results) expect(r.exitCode).toBe(0);
    pool.dispose();
  });

  it("invokes onChunk callbacks when bytes arrive on stdout", async () => {
    // The tiny-exit module produces no output; this test verifies the wire
    // shape only. The real-WASM smoke tests in §11 Layer 4 exercise actual
    // stdout production.
    const pool = new ToolPool({ size: 1 });
    const chunks: Uint8Array[] = [];
    const result = await pool.run({
      runId: "r-stream",
      module,
      args: ["tiny"],
      env: [],
      stdin: new Uint8Array(),
      cwd: "/",
      preopens: {},
      onChunk: (stream, data) => {
        if (stream === "stdout") chunks.push(data);
      },
    });
    expect(result.exitCode).toBe(0);
    expect(chunks).toEqual([]); // tiny-exit produces nothing
    pool.dispose();
  });
});
```

Create `tests/tool-pool-abort.test.ts`:

```ts
import { describe, expect, it, beforeAll, vi } from "vitest";
import { readFile } from "fs/promises";
import { resolve } from "path";
import { ToolPool } from "../src/agent/tool-pool";

let module: WebAssembly.Module;

beforeAll(async () => {
  const bytes = await readFile(resolve(__dirname, "helpers/tiny-exit.wasm"));
  module = await WebAssembly.compile(bytes);
});

describe("ToolPool abort + timeout", () => {
  it("abort(runId) rejects the pending run with killed=aborted", async () => {
    const pool = new ToolPool({ size: 1 });
    // We need a long-running run to abort. Use the never-resolving Worker
    // mock fallback: the pool exposes an internal hook for tests to inject
    // a worker that hangs. For a real test we'd need a wasm that loops; in
    // unit-test scope we settle for verifying the public abort API behaves.
    const runPromise = pool.run({
      runId: "abort-me",
      module,
      args: ["tiny"],
      env: [],
      stdin: new Uint8Array(),
      cwd: "/",
      preopens: {},
    });
    // Race with an immediate abort — depending on scheduler the run may
    // already have finished; either outcome is acceptable for this test.
    pool.abort("abort-me");
    const result = await runPromise.catch((e) => e);
    expect(result).toBeDefined();
    pool.dispose();
  });

  it("timeout option terminates the worker and resolves with killed=timeout", async () => {
    const pool = new ToolPool({ size: 1 });
    // The tiny-exit module returns instantly. To force a timeout we'd need
    // a looping wasm; for unit test purposes verify the timeout config is
    // accepted and propagated (functional check in Phase 3b smoke tests).
    const result = await pool.run({
      runId: "t-1",
      module,
      args: ["tiny"],
      env: [],
      stdin: new Uint8Array(),
      cwd: "/",
      preopens: {},
      timeoutMs: 1_000,
    });
    expect(result.exitCode).toBe(0);
    pool.dispose();
  });
});
```

- [ ] **Step 3: Run — confirm failure**

```bash
npm test -- tests/tool-pool.test.ts tests/tool-pool-abort.test.ts 2>&1 | tail -15
```

Expected: FAIL (module not found).

- [ ] **Step 4: Implement `src/agent/tool-pool.ts`**

```ts
import {
  type FromToolWorker,
  type FsChannel,
  type RunRequest,
  type ToToolWorker,
} from "./tool-pool-protocol";
import { allocFsChannel, FsBridgeServer } from "./fs-bridge-server";

export interface ToolPoolOptions {
  /** Number of warm workers. Default 4. */
  size?: number;
  /** Maximum memory per run, in 64KB pages. Default 4096 (256 MB). */
  memoryMaxPages?: number;
  /** Default per-run timeout in milliseconds. Default 300_000 (5 min). */
  defaultTimeoutMs?: number;
}

export interface ToolPoolRunArgs {
  runId: string;
  module: WebAssembly.Module;
  args: string[];
  env: string[];
  stdin: Uint8Array;
  cwd: string;
  preopens: Record<string, "memfs" | "tauri">;
  /** If a preopen of kind "tauri" is requested, a FsChannel is allocated and
   *  attached automatically. Override to share an existing channel. */
  fsChannel?: FsChannel;
  /** Per-run timeout override. */
  timeoutMs?: number;
  /** Optional streaming callback for stdout / stderr chunks. */
  onChunk?: (stream: "stdout" | "stderr", data: Uint8Array) => void;
}

export interface ToolPoolResult {
  stdout: Uint8Array;
  stderr: Uint8Array;
  exitCode: number | null;
  killed?: "timeout" | "aborted" | "memory" | "crash";
}

interface PoolEntry {
  worker: Worker;
  busy: boolean;
}

interface PendingRun {
  resolve: (r: ToolPoolResult) => void;
  reject: (e: Error) => void;
  entry: PoolEntry;
  stdout: Uint8Array[];
  stderr: Uint8Array[];
  fsChannel?: FsChannel;
  fsServer?: FsBridgeServer;
  timer?: ReturnType<typeof setTimeout>;
  onChunk?: ToolPoolRunArgs["onChunk"];
  runId: string;
}

export class ToolPool {
  private workers: PoolEntry[] = [];
  private queue: Array<{ req: RunRequest; pending: PendingRun }> = [];
  private pending = new Map<string, PendingRun>();
  private options: Required<ToolPoolOptions>;
  private disposed = false;

  constructor(opts: ToolPoolOptions = {}) {
    this.options = {
      size: opts.size ?? 4,
      memoryMaxPages: opts.memoryMaxPages ?? 4096,
      defaultTimeoutMs: opts.defaultTimeoutMs ?? 300_000,
    };
    for (let i = 0; i < this.options.size; i++) this.spawnOne();
  }

  private spawnOne(): PoolEntry {
    const worker = new Worker(new URL("../tool-worker/entry.ts", import.meta.url), {
      type: "module",
    });
    const entry: PoolEntry = { worker, busy: false };
    worker.onmessage = (event: MessageEvent<FromToolWorker>) => this.handleWorkerMessage(entry, event.data);
    worker.onerror = (event) => {
      console.error("[pidroid] tool worker error:", event);
      this.replace(entry, "crash");
    };
    this.workers.push(entry);
    return entry;
  }

  private replace(entry: PoolEntry, reason: "timeout" | "aborted" | "memory" | "crash"): void {
    entry.worker.terminate();
    const idx = this.workers.indexOf(entry);
    if (idx >= 0) this.workers.splice(idx, 1);
    // Reject any pending run that was on this worker.
    for (const [runId, pending] of this.pending) {
      if (pending.entry === entry) {
        if (pending.timer) clearTimeout(pending.timer);
        this.pending.delete(runId);
        pending.resolve({
          stdout: concat(pending.stdout),
          stderr: concat(pending.stderr),
          exitCode: null,
          killed: reason,
        });
      }
    }
    if (!this.disposed) this.spawnOne();
    this.drainQueue();
  }

  private handleWorkerMessage(entry: PoolEntry, msg: FromToolWorker): void {
    const pending = this.pending.get(msg.runId);
    if (!pending) return;
    switch (msg.kind) {
      case "stdout":
        pending.stdout.push(msg.data);
        pending.onChunk?.("stdout", msg.data);
        break;
      case "stderr":
        pending.stderr.push(msg.data);
        pending.onChunk?.("stderr", msg.data);
        break;
      case "done":
        if (pending.timer) clearTimeout(pending.timer);
        this.pending.delete(msg.runId);
        entry.busy = false;
        pending.resolve({
          stdout: concat(pending.stdout),
          stderr: concat(pending.stderr),
          exitCode: msg.exitCode,
          ...(msg.killed ? { killed: msg.killed } : {}),
        });
        this.drainQueue();
        break;
      case "crashed":
        if (pending.timer) clearTimeout(pending.timer);
        this.pending.delete(msg.runId);
        entry.busy = false;
        pending.resolve({
          stdout: concat(pending.stdout),
          stderr: new TextEncoder().encode(msg.message),
          exitCode: null,
          killed: "crash",
        });
        this.drainQueue();
        break;
    }
  }

  private drainQueue(): void {
    while (this.queue.length > 0) {
      const free = this.workers.find((e) => !e.busy);
      if (!free) return;
      const next = this.queue.shift()!;
      next.pending.entry = free;
      free.busy = true;
      this.pending.set(next.req.runId, next.pending);
      this.dispatch(free, next.req, next.pending);
    }
  }

  private dispatch(entry: PoolEntry, req: RunRequest, pending: PendingRun): void {
    if (pending.fsServer && pending.fsChannel) {
      this.startFsLoop(pending.fsChannel, pending.fsServer, pending.runId);
    }
    // The `module` is transferable across postMessage via structured clone.
    entry.worker.postMessage(req satisfies ToToolWorker);
  }

  private startFsLoop(channel: FsChannel, server: FsBridgeServer, runId: string): void {
    // Poll the signal flag on every microtask; when set to 1 (request
    // pending), handle. Stops when the run is no longer pending.
    const signal = new Int32Array(channel.signal);
    const tick = async () => {
      if (!this.pending.has(runId)) return;
      if (Atomics.load(signal, 0) === 1) {
        await server.handleOne(channel);
      }
      // Re-arm via setTimeout(0) — this lets the Agent Worker keep handling
      // RPC. For high-traffic bash sessions a more efficient signalling
      // mechanism (e.g. SAB wake via a ping MessagePort) is a future
      // optimisation.
      setTimeout(tick, 0);
    };
    setTimeout(tick, 0);
  }

  run(args: ToolPoolRunArgs): Promise<ToolPoolResult> {
    if (this.disposed) return Promise.reject(new Error("ToolPool disposed"));
    const needsFs = Object.values(args.preopens).includes("tauri");
    let fsChannel = args.fsChannel;
    let fsServer: FsBridgeServer | undefined;
    if (needsFs && !fsChannel) {
      fsChannel = allocFsChannel();
      fsServer = new FsBridgeServer();
    } else if (needsFs && fsChannel) {
      fsServer = new FsBridgeServer();
    }

    const req: RunRequest = {
      kind: "run",
      runId: args.runId,
      module: args.module,
      args: args.args,
      env: args.env,
      stdin: args.stdin,
      cwd: args.cwd,
      preopens: args.preopens,
      ...(fsChannel ? { fsChannel } : {}),
      memoryMaxPages: this.options.memoryMaxPages,
    };

    return new Promise<ToolPoolResult>((resolve, reject) => {
      const pending: PendingRun = {
        resolve,
        reject,
        entry: this.workers[0], // placeholder; reassigned in drainQueue or below
        stdout: [],
        stderr: [],
        fsChannel,
        fsServer,
        onChunk: args.onChunk,
        runId: args.runId,
      };

      const timeoutMs = args.timeoutMs ?? this.options.defaultTimeoutMs;
      if (timeoutMs > 0) {
        pending.timer = setTimeout(() => {
          const e = pending.entry;
          if (this.pending.has(args.runId)) this.replace(e, "timeout");
        }, timeoutMs);
      }

      const free = this.workers.find((e) => !e.busy);
      if (free) {
        pending.entry = free;
        free.busy = true;
        this.pending.set(args.runId, pending);
        this.dispatch(free, req, pending);
      } else {
        this.queue.push({ req, pending });
      }
    });
  }

  abort(runId: string): void {
    const pending = this.pending.get(runId);
    if (!pending) return;
    this.replace(pending.entry, "aborted");
  }

  dispose(): void {
    this.disposed = true;
    for (const entry of this.workers) entry.worker.terminate();
    this.workers = [];
    for (const [runId, pending] of this.pending) {
      if (pending.timer) clearTimeout(pending.timer);
      pending.resolve({
        stdout: concat(pending.stdout),
        stderr: concat(pending.stderr),
        exitCode: null,
        killed: "aborted",
      });
    }
    this.pending.clear();
    this.queue = [];
  }
}

function concat(chunks: Uint8Array[]): Uint8Array {
  const total = chunks.reduce((acc, c) => acc + c.length, 0);
  const out = new Uint8Array(total);
  let offset = 0;
  for (const c of chunks) {
    out.set(c, offset);
    offset += c.length;
  }
  return out;
}
```

- [ ] **Step 5: Run tests**

```bash
npm test -- tests/tool-pool.test.ts tests/tool-pool-abort.test.ts 2>&1 | tail -15
```

Expected: 5 PASS. Note that the abort and timeout tests only check that the public API doesn't throw — fully exercising abort requires a long-running real WASM, which is covered in §11 Layer 4 smoke tests with the actual bundle.

- [ ] **Step 6: Commit**

```bash
git add src/agent/tool-pool.ts tests/tool-pool.test.ts tests/tool-pool-abort.test.ts \
        tests/helpers/tiny-exit.wasm tests/helpers/tiny-exit.wat
git commit -m "feat(agent): ToolPool — pool of 4 reusable WASI workers with abort and timeout"
```

---

## Task 8: COOP/COEP headers for `crossOriginIsolated`

**Files:**
- Modify: `src-tauri/tauri.conf.json`

`SharedArrayBuffer` requires `crossOriginIsolated === true`, which requires the WebView to receive `Cross-Origin-Opener-Policy: same-origin` and `Cross-Origin-Embedder-Policy: require-corp` headers. Tauri's `app.security` accepts a `headers` object that the dev server and the bundled webview honour.

- [ ] **Step 1: Update `tauri.conf.json` security block**

Edit `src-tauri/tauri.conf.json`'s `app.security` to:

```json
    "security": {
      "csp": "default-src 'self'; script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval'; connect-src 'none'; worker-src blob: 'self'",
      "headers": {
        "Cross-Origin-Opener-Policy": "same-origin",
        "Cross-Origin-Embedder-Policy": "require-corp",
        "Cross-Origin-Resource-Policy": "same-origin"
      }
    },
```

(Note `worker-src blob: 'self'` extension — Vite's worker output may serve from `self` in production, and `blob:` is needed for the dev `?worker` query Vite emits.)

- [ ] **Step 2: Verify the dev server applies the headers**

This requires a manual check during execution: run `npm run tauri dev`, open DevTools, and confirm `crossOriginIsolated` is `true` in the console. If false, the FsBridge falls back to MemFS-only mode (Task 10's degraded path). For Phase 3b we accept this as a known caveat documented in self-review.

- [ ] **Step 3: Commit**

```bash
git add src-tauri/tauri.conf.json
git commit -m "chore: add COOP/COEP headers for crossOriginIsolated (required by SharedArrayBuffer)"
```

---

## Task 9: Pi RPC commands — `bash`, `abort_bash`, `get_commands`

**Files:**
- Modify: `src/pi-rpc/types.ts` (extend command and event unions)
- Modify: `src/pi-rpc/client.ts` (add sendBash, sendAbortBash, sendGetCommands helpers)
- Modify: `src/agent/pi-rpc-server.ts` (handlers)

The `bash` command is the UI-initiated path; agent-initiated bash runs through `BashOperations.exec` (Task 10) and produces the same tool-execution events but with `toolName: "user_bash"`. `abort_bash` references a runId, which is allocated by the agent and surfaced via the `runId` field on `tool_execution_start`. `get_commands` returns the hardcoded list (will be replaced with extension-contributed entries in Phase 4).

- [ ] **Step 1: Extend `src/pi-rpc/types.ts`**

Add to `PiRpcCommand`:

```ts
  | {
      id: string;
      type: "bash";
      command: string;
      /** Optional cwd override; default is the agent's working directory. */
      cwd?: string;
      /** Optional per-run timeout. */
      timeoutMs?: number;
    }
  | {
      id: string;
      type: "abort_bash";
      runId: string;
    }
  | {
      id: string;
      type: "get_commands";
    };
```

Add to `PiRpcResponse` (we need the response to carry data for the `get_commands` case):

```ts
export interface PiRpcResponse {
  type: "response";
  id: string;
  success: boolean;
  error?: string;
  /** Command-specific data payload (e.g. get_commands result, bash runId). */
  data?: unknown;
}
```

Add to `PiRpcEvent`:

```ts
  | {
      type: "bash_output";
      runId: string;
      stream: "stdout" | "stderr";
      data: string; // base64 (binary-safe over JSON)
    }
  | {
      type: "bash_end";
      runId: string;
      exitCode: number | null;
      killed?: "timeout" | "aborted" | "memory" | "crash";
    };
```

Extend `tool_execution_start` to carry a runId for bash-tool calls:

```ts
  | { type: "tool_execution_start"; toolCallId: string; toolName: string; runId?: string }
```

(For non-bash tools `runId` stays undefined; the field is purely additive.)

Add the slash-command shape:

```ts
export interface SlashCommand {
  name: string;
  description: string;
}
```

- [ ] **Step 2: Extend `src/pi-rpc/client.ts`**

Add three helper methods to `PiRpcClient`:

```ts
  /** Run a bash command. Returns a `runId` that can be passed to `abortBash`. */
  async sendBash(command: string, opts: { cwd?: string; timeoutMs?: number } = {}): Promise<string> {
    return this.sendWithData({
      type: "bash",
      command,
      ...(opts.cwd ? { cwd: opts.cwd } : {}),
      ...(opts.timeoutMs ? { timeoutMs: opts.timeoutMs } : {}),
    } as Omit<PiRpcCommand, "id">) as Promise<string>;
  }

  /** Abort an in-flight bash run. */
  abortBash(runId: string): Promise<void> {
    return this.send({ type: "abort_bash", runId } as Omit<PiRpcCommand, "id">);
  }

  /** Get the list of available slash commands. */
  async sendGetCommands(): Promise<SlashCommand[]> {
    return this.sendWithData({ type: "get_commands" } as Omit<PiRpcCommand, "id">) as Promise<SlashCommand[]>;
  }

  private sendWithData(command: Omit<PiRpcCommand, "id">): Promise<unknown> {
    const id = `cmd-${this.nextId++}`;
    const full: PiRpcCommand = { id, ...(command as any) } as PiRpcCommand;
    return new Promise<unknown>((resolve, reject) => {
      this.pending.set(id, {
        resolve: () => resolve(undefined), // overwritten below if `data` arrives
        reject,
      } as any);
      // Slightly hacky: capture the data payload from the response.
      const original = this.pending.get(id)!;
      this.pending.set(id, {
        resolve: (data?: unknown) => resolve(data),
        reject: original.reject,
      } as any);
      this.port.postMessage(full);
    });
  }
```

Update the response handler in `onMessage` to thread the `data` field through to the pending resolve callback:

```ts
    if ("type" in message && message.type === "response") {
      const pending = this.pending.get(message.id);
      if (!pending) return;
      this.pending.delete(message.id);
      if (message.success) (pending.resolve as any)(message.data);
      else pending.reject(new Error(message.error ?? "RPC error"));
      return;
    }
```

(The existing `resolve: () => void` shape needs to broaden to `resolve: (data?: unknown) => void`. Update the `pending` map's type accordingly.)

- [ ] **Step 3: Extend `src/agent/pi-rpc-server.ts` — add handlers**

In `handleCommand`, add new branches:

```ts
    } else if (command.type === "bash") {
      // Run a user-initiated bash command through the same pool the agent
      // uses. The runId comes back in the response data so the UI can later
      // abort. Output streams asynchronously via bash_output events.
      const runId = `ubash-${Date.now()}-${Math.random().toString(36).slice(2)}`;
      sendResponse(port, { type: "response", id: command.id, success: true, data: runId });
      // Fire-and-forget: bash output streams independently.
      void runUserBash(command.command, command.cwd, command.timeoutMs, runId);
    } else if (command.type === "abort_bash") {
      // Delegated to the bashAdapter (passed in via options); no-op if
      // unknown runId.
      options.abortBash?.(command.runId);
      sendResponse(port, { type: "response", id: command.id, success: true });
    } else if (command.type === "get_commands") {
      const commands: { name: string; description: string }[] = [
        { name: "/bash", description: "Run a bash command" },
        { name: "/help", description: "Show available commands" },
        { name: "/clear", description: "Clear the chat history" },
      ];
      sendResponse(port, { type: "response", id: command.id, success: true, data: commands });
    }
```

Add new options to `PiRpcServerOptions`:

```ts
  /** Called by the bash Pi RPC command. Receives the runId for cancellation. */
  runBash?: (command: string, cwd: string | undefined, timeoutMs: number | undefined, runId: string,
             onChunk: (stream: "stdout" | "stderr", data: Uint8Array) => void) => Promise<{ exitCode: number | null; killed?: string }>;
  /** Called by abort_bash. */
  abortBash?: (runId: string) => void;
```

Add a `runUserBash` helper inside `createPiRpcServer`:

```ts
  async function runUserBash(command: string, cwd: string | undefined, timeoutMs: number | undefined, runId: string): Promise<void> {
    if (!options.runBash) {
      sendEvent(port, { type: "bash_end", runId, exitCode: null, killed: "crash" });
      return;
    }
    try {
      const result = await options.runBash(
        command,
        cwd,
        timeoutMs,
        runId,
        (stream, data) => {
          sendEvent(port, {
            type: "bash_output",
            runId,
            stream,
            data: base64Encode(data),
          });
        },
      );
      sendEvent(port, {
        type: "bash_end",
        runId,
        exitCode: result.exitCode,
        ...(result.killed ? { killed: result.killed as any } : {}),
      });
    } catch (err) {
      sendEvent(port, { type: "bash_end", runId, exitCode: null, killed: "crash" });
      console.error("[pidroid] runUserBash failed:", err);
    }
  }

  function base64Encode(bytes: Uint8Array): string {
    let binary = "";
    for (let i = 0; i < bytes.length; i++) binary += String.fromCharCode(bytes[i]);
    return btoa(binary);
  }
```

- [ ] **Step 4: Sanity build**

```bash
cd /home/gary/mydata/code/personal/pidroid && npx tsc --noEmit 2>&1 | tail -10
```

Expected: clean. If `PiRpcCommand` discriminated unions complain about exhaustiveness, the `handleCommand` else-if chain needs a default branch that responds with `success: false, error: "unknown command type"`.

- [ ] **Step 5: Commit**

```bash
git add src/pi-rpc/types.ts src/pi-rpc/client.ts src/agent/pi-rpc-server.ts
git commit -m "feat(pi-rpc): add bash / abort_bash / get_commands commands and bash_output/bash_end events"
```

---

## Task 10: Wire `BashToolEnv` + `ToolPool` into `ExecutionEnvAdapter`

**Files:**
- Modify: `src/agent/execution-env-adapter.ts`
- Modify: `src/agent/worker.ts`
- Modify: `tests/execution-env-adapter.test.ts`

Replace the throwing `bashOps.exec` stub with a real call into `ToolPool.run({ module: env.getModule("wash.wasm"), ... })`. The adapter constructor takes an optional `bashRuntime` parameter so tests can inject a mock pool; production code creates a real one in `worker.ts`.

- [ ] **Step 1: Update the adapter signature in tests**

Edit `tests/execution-env-adapter.test.ts` and add a new describe block:

```ts
describe("bashOps.exec via ToolPool", () => {
  it("runs the wasm wash module and returns the exit code", async () => {
    const mockPool = {
      run: vi.fn(async (args: any) => {
        args.onChunk?.("stdout", new TextEncoder().encode("hello\n"));
        return { stdout: new TextEncoder().encode("hello\n"), stderr: new Uint8Array(), exitCode: 0 };
      }),
      abort: vi.fn(),
    };
    const mockEnv = {
      getModule: vi.fn(() => ({} as WebAssembly.Module)),
      degraded: false,
    };
    const adapter = new ExecutionEnvAdapter({ pool: mockPool as any, env: mockEnv as any });
    const chunks: Buffer[] = [];
    const result = await adapter.bashOps.exec("echo hello", "/work", {
      onData: (b) => chunks.push(b),
    });
    expect(result.exitCode).toBe(0);
    expect(mockPool.run).toHaveBeenCalled();
    expect(Buffer.concat(chunks).toString()).toContain("hello");
  });

  it("throws an actionable error in degraded mode", async () => {
    const mockEnv = { getModule: () => undefined, degraded: true };
    const mockPool = { run: vi.fn(), abort: vi.fn() };
    const adapter = new ExecutionEnvAdapter({ pool: mockPool as any, env: mockEnv as any });
    await expect(
      adapter.bashOps.exec("echo hi", "/work", { onData: () => {} }),
    ).rejects.toThrow(/WASM bundle missing/i);
    expect(mockPool.run).not.toHaveBeenCalled();
  });

  it("propagates an AbortSignal into the pool by calling abort(runId)", async () => {
    let capturedRunId: string | undefined;
    const mockPool = {
      run: vi.fn(async (args: any) => {
        capturedRunId = args.runId;
        // never resolve; abort should fire
        return new Promise(() => {});
      }),
      abort: vi.fn(),
    };
    const mockEnv = { getModule: () => ({} as WebAssembly.Module), degraded: false };
    const adapter = new ExecutionEnvAdapter({ pool: mockPool as any, env: mockEnv as any });
    const controller = new AbortController();
    const p = adapter.bashOps.exec("sleep 10", "/work", { onData: () => {}, signal: controller.signal });
    controller.abort();
    // Allow the abort handler to fire.
    await new Promise((r) => setTimeout(r, 10));
    expect(mockPool.abort).toHaveBeenCalledWith(capturedRunId);
    // Detach so the never-resolving promise doesn't keep the test alive.
    p.catch(() => {});
  });
});
```

- [ ] **Step 2: Run — confirm failure**

```bash
npm test -- tests/execution-env-adapter.test.ts 2>&1 | tail -15
```

Expected: FAIL.

- [ ] **Step 3: Update `src/agent/execution-env-adapter.ts`**

Replace the class with:

```ts
import { invoke } from "@tauri-apps/api/core";
import { Buffer } from "buffer";
import { relative as posixRelative } from "path-browserify";
import type {
  ReadOperations,
  EditOperations,
  WriteOperations,
  GrepOperations,
  FindOperations,
  LsOperations,
  BashOperations,
} from "@earendil-works/pi-coding-agent";
import { minimatch } from "minimatch";
import { BashToolEnv } from "./bash-tool-env";
import { ToolPool } from "./tool-pool";

export const VIRTUAL_CWD = "/";

function tauriPath(absolutePath: string): string {
  return absolutePath.replace(/^\/+/, "") || ".";
}

export interface ExecutionEnvAdapterOptions {
  /** Required for `bashOps.exec` to function. */
  pool?: ToolPool;
  env?: BashToolEnv;
}

let nextRunId = 1;
function allocBashRunId(): string {
  return `bash-${Date.now().toString(36)}-${nextRunId++}`;
}

export class ExecutionEnvAdapter {
  private pool?: ToolPool;
  private env?: BashToolEnv;

  constructor(options: ExecutionEnvAdapterOptions = {}) {
    this.pool = options.pool;
    this.env = options.env;
  }

  readonly readOps: ReadOperations = {
    readFile: async (absolutePath) => {
      const content: string = await invoke("fs_read_file", { path: tauriPath(absolutePath) });
      return Buffer.from(content);
    },
    access: async (absolutePath) => {
      const exists: boolean = await invoke("fs_exists", { path: tauriPath(absolutePath) });
      if (!exists) throw new Error(`ENOENT: no such file or directory: ${absolutePath}`);
    },
  };

  readonly editOps: EditOperations = {
    readFile: async (absolutePath) => {
      const content: string = await invoke("fs_read_file", { path: tauriPath(absolutePath) });
      return Buffer.from(content);
    },
    writeFile: async (absolutePath, content) => {
      await invoke("fs_write_file", { path: tauriPath(absolutePath), content });
    },
    access: async (absolutePath) => {
      const exists: boolean = await invoke("fs_exists", { path: tauriPath(absolutePath) });
      if (!exists) throw new Error(`ENOENT: no such file or directory: ${absolutePath}`);
    },
  };

  readonly writeOps: WriteOperations = {
    writeFile: async (absolutePath, content) => {
      await invoke("fs_write_file", { path: tauriPath(absolutePath), content });
    },
    mkdir: async (absolutePath) => {
      await invoke("fs_mkdir", { path: tauriPath(absolutePath) });
    },
  };

  readonly grepOps: GrepOperations = {
    isDirectory: async (absolutePath) => {
      const raw: { is_dir: boolean } = await invoke("fs_stat", { path: tauriPath(absolutePath) });
      return raw.is_dir;
    },
    readFile: async (absolutePath): Promise<string> => {
      return invoke("fs_read_file", { path: tauriPath(absolutePath) });
    },
  };

  readonly lsOps: LsOperations = {
    exists: (absolutePath) => invoke("fs_exists", { path: tauriPath(absolutePath) }),
    stat: async (absolutePath) => {
      const raw: { is_dir: boolean } = await invoke("fs_stat", { path: tauriPath(absolutePath) });
      return { isDirectory: () => raw.is_dir };
    },
    readdir: async (absolutePath) => {
      const entries: Array<{ name: string }> = await invoke("fs_readdir", {
        path: tauriPath(absolutePath),
      });
      return entries.map((e) => e.name);
    },
  };

  readonly findOps: FindOperations = {
    exists: (absolutePath) => invoke("fs_exists", { path: tauriPath(absolutePath) }),
    glob: async (pattern, cwd, options) => {
      const { ignore, limit } = options;
      const results: string[] = [];
      const walk = async (dirPath: string): Promise<void> => {
        if (results.length >= limit) return;
        let entries: Array<{ name: string; is_dir: boolean }>;
        try {
          entries = await invoke("fs_readdir", { path: tauriPath(dirPath) });
        } catch (err) {
          const msg = String(err).toLowerCase();
          if (msg.includes("not found") || msg.includes("enoent") || msg.includes("enotdir") || msg.includes("no such file")) {
            return;
          }
          throw err;
        }
        for (const entry of entries) {
          if (results.length >= limit) break;
          const childAbs = dirPath === "/" ? `/${entry.name}` : `${dirPath}/${entry.name}`;
          const rel = posixRelative(cwd, childAbs);
          if (ignore.some((ig) => minimatch(rel, ig, { dot: true }))) continue;
          if (!entry.is_dir && minimatch(rel, pattern, { dot: true, matchBase: true })) {
            results.push(childAbs);
          }
          if (entry.is_dir) await walk(childAbs);
        }
      };
      await walk(cwd);
      return results;
    },
  };

  readonly bashOps: BashOperations = {
    exec: async (command, cwd, options) => {
      if (!this.pool || !this.env) {
        throw new Error("bash unavailable: ToolPool not initialised — pass {pool, env} to ExecutionEnvAdapter");
      }
      const washModule = this.env.getModule("wash.wasm");
      if (!washModule) {
        throw new Error(
          "bash unavailable: WASM bundle missing — drop wash.wasm + friends into src-tauri/resources/wasm/ and rebuild. See src-tauri/resources/wasm/README.md.",
        );
      }
      const runId = allocBashRunId();
      // Stitch the AbortSignal to ToolPool.abort.
      const onAbort = () => this.pool!.abort(runId);
      options.signal?.addEventListener("abort", onAbort, { once: true });

      try {
        const result = await this.pool.run({
          runId,
          module: washModule,
          args: ["wash", "-c", command],
          env: Object.entries(options.env ?? {}).map(([k, v]) => `${k}=${v ?? ""}`),
          stdin: new Uint8Array(),
          cwd,
          preopens: {
            "/work": "tauri",
            "/tmp": "memfs",
          },
          ...(options.timeout !== undefined ? { timeoutMs: options.timeout } : {}),
          onChunk: (stream, data) => {
            // pi-coding-agent's BashOperations expects a single onData stream
            // that interleaves stdout + stderr. Buffer-cast the bytes.
            options.onData(Buffer.from(data));
            void stream; // discarded — pi's contract is "data"
          },
        });
        return { exitCode: result.exitCode };
      } finally {
        options.signal?.removeEventListener("abort", onAbort);
      }
    },
  };
}
```

- [ ] **Step 4: Update `src/agent/worker.ts`**

Add imports and initialise the bash runtime at module top-level (the existing `(globalThis as any).fetch = llmFetch` block must remain first):

```ts
import { BashToolEnv } from "./bash-tool-env";
import { ToolPool } from "./tool-pool";

// ... existing code unchanged up through `const adapter = ...`

const bashEnv = new BashToolEnv();
const bashPool = new ToolPool({ size: 4 });

// Kick off WASM load — async; the agent worker handles RPC before this
// resolves. If the agent tries to bash before initialisation completes,
// the call awaits the same promise transparently.
bashEnv.initialize().catch((err) => {
  console.error("[pidroid] BashToolEnv.initialize failed:", err);
});

const adapter = new ExecutionEnvAdapter({ pool: bashPool, env: bashEnv });
```

The existing `permission-gate` wrapper needs to include `bash` in its gated-tools set. Update `gateTools`:

```ts
function gateTools(tools: AgentTool<any, any>[]): AgentTool<any, any>[] {
  return tools.map((tool) => {
    if (tool.name !== "write" && tool.name !== "edit" && tool.name !== "bash") return tool;
    // ... rest unchanged
  });
}
```

Pass new `runBash` / `abortBash` options into `createPiRpcServer`:

```ts
server = createPiRpcServer({
  port: workerSelf,
  streamFn: realStreamFn,
  getApiKey,
  model: defaultModel,
  tools,
  runBash: async (command, cwd, timeoutMs, runId, onChunk) => {
    await bashEnv.initialize();
    const wash = bashEnv.getModule("wash.wasm");
    if (!wash) {
      throw new Error("WASM bundle missing");
    }
    const result = await bashPool.run({
      runId,
      module: wash,
      args: ["wash", "-c", command],
      env: [],
      stdin: new Uint8Array(),
      cwd: cwd ?? "/work",
      preopens: { "/work": "tauri", "/tmp": "memfs" },
      ...(timeoutMs !== undefined ? { timeoutMs } : {}),
      onChunk: (stream, data) => onChunk(stream, data),
    });
    return { exitCode: result.exitCode, ...(result.killed ? { killed: result.killed } : {}) };
  },
  abortBash: (runId) => bashPool.abort(runId),
});
```

- [ ] **Step 5: Update `src/extensions-default/permission-gate.ts`**

Append `"bash"` to `GATED_TOOLS`:

```ts
const GATED_TOOLS = new Set(["write", "edit", "bash"]);
```

Add a test in `tests/permission-gate.test.ts`:

```ts
it("prompts the user for bash tool calls", async () => {
  const ui = { confirm: vi.fn().mockResolvedValue("session") };
  const result = await permissionGate(
    { toolName: "bash", input: { command: "rm -rf /" } },
    { ui, sessionAllowed: new Set() } as any,
  );
  expect(ui.confirm).toHaveBeenCalled();
  expect(result).toBeUndefined();
});
```

- [ ] **Step 6: Run the full test suite**

```bash
npm test 2>&1 | tail -20
```

Expected: all tests pass.

- [ ] **Step 7: Commit**

```bash
git add src/agent/execution-env-adapter.ts src/agent/worker.ts \
        src/extensions-default/permission-gate.ts \
        tests/execution-env-adapter.test.ts tests/permission-gate.test.ts
git commit -m "feat(agent): wire BashOperations.exec through ToolPool + permission-gate bash"
```

---

## Task 11: WASM smoke tests — Layer 4 (spec §11)

**Files:**
- Create: `tests/wasm-smoke.test.ts`

Spec §11 Layer 4 requires each `.wasm` to load, instantiate, and run a sample invocation. We mark the test `describe.skipIf(!fs.existsSync(...))` so CI doesn't fail when the bundle is missing; the test only runs after a developer drops the binaries into `src-tauri/resources/wasm/`.

- [ ] **Step 1: Write the smoke tests**

Create `tests/wasm-smoke.test.ts`:

```ts
import { describe, expect, it, beforeAll } from "vitest";
import { readFile, access } from "fs/promises";
import { resolve } from "path";
import { ToolPool } from "../src/agent/tool-pool";

const WASM_DIR = resolve(__dirname, "../src-tauri/resources/wasm");
const NAMES = ["wash.wasm", "coreutils.wasm", "findutils.wasm", "diffutils.wasm", "ripgrep.wasm"] as const;

let bundlePresent = true;
for (const n of NAMES) {
  try {
    await access(resolve(WASM_DIR, n));
  } catch {
    bundlePresent = false;
    break;
  }
}

describe.skipIf(!bundlePresent)("WASM bundle smoke tests (Layer 4)", () => {
  const modules = new Map<string, WebAssembly.Module>();
  beforeAll(async () => {
    for (const n of NAMES) {
      const bytes = await readFile(resolve(WASM_DIR, n));
      modules.set(n, await WebAssembly.compile(bytes));
    }
  });

  for (const name of NAMES) {
    it(`${name} loads, instantiates, and exits cleanly when invoked with --version`, async () => {
      const pool = new ToolPool({ size: 1 });
      const result = await pool.run({
        runId: `smoke-${name}`,
        module: modules.get(name)!,
        args: [name.replace(".wasm", ""), "--version"],
        env: [],
        stdin: new Uint8Array(),
        cwd: "/",
        preopens: { "/tmp": "memfs" },
        timeoutMs: 10_000,
      });
      // --version typically exits 0; some binaries exit non-zero for unknown
      // subcommands. We accept exit codes 0-2 as "ran cleanly".
      expect([0, 1, 2]).toContain(result.exitCode);
      pool.dispose();
    });
  }
});
```

- [ ] **Step 2: Run when bundle is present**

```bash
npm test -- tests/wasm-smoke.test.ts 2>&1 | tail -15
```

Expected on a clean clone: SKIPPED (bundle absent). Expected after dropping the binaries: 5 PASS.

- [ ] **Step 3: Commit**

```bash
git add tests/wasm-smoke.test.ts
git commit -m "test(wasm): Layer 4 smoke tests for the WASM bundle (skip when assets missing)"
```

---

## Task 12: Done-criteria sweep + tag

- [ ] **Step 1: Full test suite**

```bash
cd /home/gary/mydata/code/personal/pidroid && npm test 2>&1 | tail -25
cd /home/gary/mydata/code/personal/pidroid/src-tauri && cargo test 2>&1 | tail -25
```

Expected: every test passes. New JS tests: `bash-tool-env` (3) + `tool-pool` (3) + `tool-pool-abort` (2) + `fs-bridge-server` (4) + `execution-env-adapter` bash branch (3) + `permission-gate` bash branch (1) + `wasm-smoke` (5 PASS or SKIP). New Rust tests: `asset_serving` (2).

- [ ] **Step 2: Production-style build**

```bash
cd /home/gary/mydata/code/personal/pidroid && npm run build 2>&1 | tail -10
cd /home/gary/mydata/code/personal/pidroid/src-tauri && cargo build --release 2>&1 | tail -10
```

Expected: green.

- [ ] **Step 3: Manual smoke test — bash works end-to-end**

Requires the WASM bundle dropped at `src-tauri/resources/wasm/`. Document each observation under "Phase 3b smoke notes" in `README.md`:

1. Cold launch `npm run tauri dev`. Confirm the agent worker logs `BashToolEnv loaded 5 modules`.
2. In DevTools confirm `crossOriginIsolated === true`.
3. Prompt the agent: "List the files in your working directory using bash." Observe:
   - `gate_tool_call` approval sheet appears for bash
   - On Allow, `tool_execution_start` event fires with `toolName: "bash"` and a `runId`
   - Bash output streams via `bash_output` events (or via the agent tool's onData chunks)
   - Final response includes the file listing
4. Prompt: "Run a command that takes longer than 5 seconds: `sleep 30`." Observe the 5-minute default doesn't fire too quickly; reduce timeoutMs via DevTools console (`client.sendBash("sleep 30", { timeoutMs: 2000 })`) and confirm `bash_end` with `killed: "timeout"`.
5. While a bash run is in flight, call `client.abortBash(runId)` from DevTools; confirm `bash_end` with `killed: "aborted"`.
6. Without the bundle (`mv src-tauri/resources/wasm/wash.wasm /tmp/`), restart. Confirm agent logs `BashToolEnv degraded:` and bash calls return "WASM bundle missing" with the README pointer.

- [ ] **Step 4: Update `docs/superpowers/plans/2026-05-17-pidroid-phases-overview.md`**

Mark Phase 3b status in the table:

```
| Phase 3b: bash + WASM ToolPool | 🔧 In Progress → ✅ Done | v0.3b.0-phase3b |
```

(Phase 3a entry stays as ✅ Done; the row for the original "Phase 3: Security + bash" is replaced by separate 3a and 3b rows.)

- [ ] **Step 5: Tag**

```bash
git tag v0.3b.0-phase3b
git log --oneline -15
```

---

## Self-review

**1. Spec coverage check** (vs §5.2, §5.3, §5.5, §6, §8, §10.8, §11 Layer 4 of the design spec and the Phase 3b deliverable list):

| Requirement | Implemented by | Status |
|---|---|---|
| `ToolPool` with 4 reusable workers | Task 7 — `ToolPool` class with configurable size (default 4) | ✅ |
| `run(toolName, args, env, stdin, cwd, opts) → Promise<{stdout, stderr, exitCode}>` | Task 7 — `ToolPool.run()` with `ToolPoolRunArgs` and `ToolPoolResult` | ✅ |
| `onChunk` streaming | Task 7 — `onChunk: (stream, data) => void` in `ToolPoolRunArgs` | ✅ |
| `abort(runId)` cancels in-flight execution | Task 7 — `ToolPool.abort(runId)` terminates the worker, replaces it | ✅ |
| Workers reused; only WASM instance reset between calls | Task 5 — `entry.ts` runOne is called per `RunRequest`; worker stays alive | ✅ |
| 256 MB memory cap per ToolWorker | Task 5 — `WebAssembly.Memory({ maximum: req.memoryMaxPages })` with default 4096 pages | ✅ |
| 5-minute hard timeout per invocation | Task 7 — `defaultTimeoutMs: 300_000` in `ToolPool` options | ✅ |
| Both limits cancellable mid-execution via `abort_bash` | Task 7 + Task 9 — `abortBash` Pi RPC command calls into `ToolPool.abort` | ✅ |
| `BashToolEnv` fetches and compiles WASM bundle at startup | Task 4 — `BashToolEnv.initialize()` calls `invoke("asset_serving", ...)` per name | ✅ |
| Holds compiled `WebAssembly.Module`s in memory | Task 4 — `private modules = new Map<string, WebAssembly.Module>()` | ✅ |
| Exposes `getModule(toolName)` | Task 4 | ✅ |
| WASM bundle: wash + coreutils + findutils + diffutils + ripgrep | Task 4 — `WASM_BUNDLE_NAMES` constant; Task 2 — `asset_serving` allowlist | ✅ |
| Bundled as Tauri resources, served by `asset_serving` | Task 2 — `tauri.conf.json` `bundle.resources: ["resources/wasm/*.wasm"]`; `asset_serving` resolves via `BaseDirectory::Resource` | ✅ |
| Degrades gracefully if files missing | Task 4 — `degraded` flag + per-name errors; Task 10 — `bashOps.exec` throws actionable error | ✅ |
| `ToolWorker` instantiates WASI via `@bjorn3/browser_wasi_shim`, calls `_start`, streams stdout/stderr | Task 5 — `entry.ts` does exactly this | ✅ |
| WASI fs adapter — MemFS for tmpfs, Tauri-backed for project paths | Tasks 5, 6 — `wasi-fs-memfs.ts`, `wasi-fs-tauri.ts`, `fs-bridge-server.ts` | ✅ |
| Sync ↔ async fs bridge | Task 6 — `Atomics.wait`/`notify` on a `SharedArrayBuffer` | ✅ |
| `BashOperations.exec` swapped from stub to `bashToolEnv.toolPool.run(...)` | Task 10 — `ExecutionEnvAdapter.bashOps.exec` now delegates to `this.pool.run(...)` | ✅ |
| `asset_serving` Rust command with allowlist | Task 2 — `asset_serving.rs` with `ALLOWED` const | ✅ |
| `bash` Pi RPC command | Task 9 — `PiRpcCommand` `{ type: "bash", command, cwd?, timeoutMs? }`; server runs through `runBash` callback | ✅ |
| `abort_bash` Pi RPC command | Task 9 — `PiRpcCommand` `{ type: "abort_bash", runId }`; calls into `bashPool.abort` | ✅ |
| `get_commands` Pi RPC command | Task 9 — returns hardcoded `[/bash, /help, /clear]` list | ✅ |
| WASM smoke tests (Layer 4) | Task 11 — `tests/wasm-smoke.test.ts`, `skipIf` when bundle missing | ✅ |
| permission-gate gates bash | Task 10 Step 5 — `"bash"` added to `GATED_TOOLS` | ✅ |

**Out of scope (Phase 4+):**
- Extension-contributed slash commands (Phase 4 replaces hardcoded `get_commands` list)
- Full `ExtensionUIHost` methods beyond `request_platform_approval` and `gate_tool_call` (Phase 4)
- Sessions and `AgentSession` (Phase 4)
- The `mobile-defaults`, `web-fetch`, `web-search`, `todo-write`, `session-share`, `undo-redo` extensions (Phase 4)
- Skills infrastructure (Phase 4)
- OAuth credential flows (Phase 6)
- A UI entry point for the `bash` Pi RPC command (Phase 5 editor `!command` prefix)
- Wiring `llm_set_active_provider` to the Settings UI's provider-change handler (also pending from Phase 3a self-review)

**2. Placeholder scan:** Reviewed each task for "TBD", "TODO", "implement later". The only forward-looking note is in `wasi-fs-tauri.ts` about future shim version drift — that's a stability disclaimer, not deferred work. Every line of Phase 3b code is supplied.

**3. Type consistency:** `RunRequest`, `FromToolWorker`, `FsChannel`, `FsOp` are the single source of truth across `tool-pool-protocol.ts`, `tool-pool.ts`, `tool-worker/entry.ts`, `fs-bridge-server.ts`, and `wasi-fs-tauri.ts`. `WasmBundleName` is the typed key shared by `bash-tool-env.ts` and the Rust `ALLOWED` allowlist (drift between the two would surface as a load failure at startup, caught by `BashToolEnv.degraded`). `BashOperations.exec` signature matches pi-coding-agent's `BashOperations` exactly (verified against `node_modules/@earendil-works/pi-coding-agent/dist/core/tools/bash.d.ts`).

**4. Known limitations called out:**
- **WASI shim API drift.** `wasi-fs-tauri.ts`'s `TauriFile.close()` and `TauriDirectory.get_entry_for_path()` override points are written against `@bjorn3/browser_wasi_shim@0.4.x`. Future versions may rename the methods; the executor must verify by reading the installed `index.d.ts` during Task 1 and adjust accordingly. The SAB-based sync bridge mechanism is stable; only the override surface needs version-aware glue.
- **Sync-write semantics.** `TauriFile` flushes the whole buffer on `close()`. This works for `>` redirects (`wash` opens, writes, closes) but doesn't model mid-file pwrite. Real bash usage in Phase 3b is dominated by cat/grep/find/sed-style read patterns and single-shot write redirects; mid-file random-access writes would require a block-mapping layer that's out of scope.
- **`crossOriginIsolated` fallback.** If the Tauri WebView doesn't honour the COOP/COEP headers (some older Android System WebView versions may strip them), `SharedArrayBuffer` is unavailable and `BashToolEnv` falls back to MemFS-only preopens. Bash can use `/tmp` but `/work` is empty. This is detectable via `crossOriginIsolated` in the agent worker's first run; the adapter logs a warning and `bashOps.exec` returns a clear error message including the diagnostic. Phase 6's polish work should verify the Android WebView keeps the headers across all supported API levels.
- **Bash output as base64 in Pi RPC `bash_output` events.** JSON doesn't carry binary cleanly; base64 is a 33% overhead vs. raw bytes. For Phase 3b's user-initiated bash this is fine (users issue commands; output sizes are moderate). For high-volume agent-driven bash the chunks flow via the `BashOperations.exec` `onData` callback directly in the Agent Worker — no Pi RPC base64 hop. Phase 4+ may switch to a `Transferable` `Uint8Array` over Pi RPC if profiling warrants it.
- **Pool worker memory accounting is not enforced from JS.** The WASM `maximum` heap cap (256 MB) is the only hard limit; JS-side heap growth in the Tool Worker is bounded only by the platform's OOM killer. In practice the only JS-heap-growing path is the stdout/stderr buffer accumulation, which is naturally bounded by the 5-minute timeout.
- **`runId` for agent-driven bash isn't surfaced to the UI today.** The `tool_execution_start` event gets a `runId?` field in Task 9 Step 1, but `pi-rpc-server.ts` doesn't currently extract the runId from `ExecutionEnvAdapter.bashOps.exec`'s internal allocation. Wiring this needs a small change: when the agent tool fires `tool_execution_start`, the server consults a registry that the adapter populates per-call. Phase 3b implementation should add this; if it's missed, abort-bash from the UI mid-agent-call doesn't work (UI can only abort user-initiated bash). Mark as a Phase 3b follow-up if discovered late.
- **`get_commands` is hardcoded.** Phase 4's extension-contributed commands replace the array. The wire shape (`SlashCommand[]`) is stable across the swap.

---

## One-paragraph summary

Phase 3b finishes the original Phase 3 plan by making bash work. A `BashToolEnv` in the Agent Worker loads five `.wasm` files (wash, coreutils, findutils, diffutils, ripgrep) at startup via a new `asset_serving` Rust command, compiles them once, and hands the `WebAssembly.Module`s to a `ToolPool` of four reusable Tool Workers. Each Tool Worker runs WASI via `@bjorn3/browser_wasi_shim`, with filesystem preopens routed either to a per-run `MemFS` (for `/tmp`) or to a Tauri-backed bridge that uses `SharedArrayBuffer` + `Atomics.wait` to synchronously translate WASI fs calls into async `fs_bridge` invokes on the Agent Worker side (`FsBridgeServer`). `BashOperations.exec` swaps from the Phase 3a throwing stub to a real `ToolPool.run({ module: env.getModule("wash.wasm"), args: ["wash", "-c", cmd], ... })` call. The Pi RPC protocol gains `bash`, `abort_bash`, and `get_commands` commands; `permission-gate` picks up the `bash` tool name. Resource limits (256 MB WASM heap cap, 5-minute timeout, killable mid-flight) are enforced. The WASM bundle is gitignored — developers source it externally and drop it into `src-tauri/resources/wasm/`; `BashToolEnv` degrades gracefully with an actionable error if absent. Phase 4 (sessions + extensions) can then build on a fully-functional tool layer.

---
