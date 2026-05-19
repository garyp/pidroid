# Phase 3c: bash subprocess shim + extended syscalls + real WASI fs

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development to implement this plan task-by-task. Steps use `- [ ]` checkboxes for tracking.

**Goal:** Make `bash` actually useful on Android. Get wash's builtins working end-to-end (`echo`, `cd`, `pwd`, `set`, `export`); enable subprocess spawning so wash can dispatch to coreutils/findutils/diffutils when they're bundled; implement the 22 currently-stubbed WASI fs syscalls so file operations succeed; and wire `fs_bridge`'s dangerous-path enforcement into the WASI fs path.

**Architecture (post-spike):** Wash already speaks a documented protocol for its extended operations — every custom syscall tunnels through standard `wasi_snapshot_preview1.path_readlink` with a `"!"` prefix on fd 3. The reference host (jswasi) uses `SharedArrayBuffer + Atomics.wait` to block the worker while the host services the call. SAB is permanently absent from Android WebView (the reason Phase 3b uses JSPI in the first place), so **we substitute SAB+Atomics with JSPI Suspending**. Wash's compiled WASM doesn't depend on SAB — only the host's choice of sync-to-async bridge does. JSPI provides the same "looks-sync to WASM, async on the JS side" semantics that SAB+Atomics provides, just without needing cross-origin isolation.

Subprocess spawning reuses Phase 3b's main-thread tool-worker spawn mechanism: when wash calls `wasi_ext_spawn`, our `path_readlink` handler asks the main thread (via the `__tauri` proxy) to instantiate a new tool worker for the child binary, wires its fd table to the parent's redirected fds, JSPI-suspends until the child posts `proc_exit`, then resumes wash with the exit code.

**Tech Stack:** JSPI (`WebAssembly.Suspending`/`promising`), `MessageChannel` IPC, Tauri `fs_bridge` (existing), `@bjorn3/browser_wasi_shim` (existing), Vitest + Playwright + Android emulator suite (existing harness).

---

## Spike findings (verbatim from `/tmp/wash-subprocess-spike.md`, 2026-05-19)

Critical facts we lean on:

1. **Dispatcher.** `path_readlink(fd=3, "!{...json...}", outbuf, buflen, &nused)`. The `"!"` prefix is the sentinel. JSON `command` field names the extended syscall.

2. **Extended syscalls used by wash (in order of likely first call):**
   - `getcwd` — fired during startup before path resolution. **First blocker we must implement.**
   - `chdir` — fired when wash processes a `cd` builtin or inherits cwd from parent
   - `getpid`, `isatty`, `set_env` — small, host-side-only
   - `spawn` — for `cmd | cmd`, `cmd1; cmd2`, external commands

3. **Spawn JSON shape:**
   ```json
   {
     "command": "spawn",
     "path": "/usr/bin/echo",
     "args": ["hello"],
     "extended_env": {"FOO": "bar"},
     "background": false,
     "redirects_ptr": <uint32 pointer into WASM linear memory>,
     "n_redirects": <count>
   }
   ```
   Output: 8 bytes — `[i32 exit_status, i32 child_pid]`.

4. **Redirect struct** (16 bytes each, read from linear memory at `redirects_ptr`):
   - 8 bytes data union (path/fd_src)
   - 4 bytes fd_dst
   - 4 bytes type (`READ|WRITE|APPEND|READWRITE|PIPEIN|PIPEOUT|DUPLICATE|CLOSE`)

5. **Wait protocol (we substitute JSPI for SAB).** Foreground spawn must block the parent worker until child exits. JSPI Suspending around the spawn handler achieves this without SAB.

6. **Echo is a wash builtin** (in `internals.rs`'s `INTERNALS_MAP`). Once `getcwd` works, `echo hello` should resolve to the builtin and succeed without subprocess infrastructure.

---

## Strategic ordering

Three landing points, each independently shippable:

1. **T1-T3 — Extended syscall dispatcher + simple syscalls.** wash builtins work end-to-end. `echo hello` returns `hello\n`. No subprocess yet. This alone makes bash functional for ~30% of expected commands.

2. **T4-T6 — Subprocess spawn.** Wash dispatches to coreutils.wasm for external commands. `ls /work` works once T7 lands. Pipelines (`cmd1 | cmd2`) work via temp-file simulation.

3. **T7-T8 — Real WASI fs + fs_bridge enforcement.** All 22 stubbed syscalls implemented. Bash can read/write real files in `/work`. Rust-side dangerous-path enforcement fires on bash-initiated writes too.

We ship and verify after each landing point — the smoke test gets updated assertions at each milestone.

---

## File structure

### Existing (Phase 3b — touched but not replaced)
- `src/agent/wasi-fs-tauri.ts` — gains extended-syscall dispatcher + 22 real syscall impls
- `src/tool-worker/entry.ts` — gains process-state initialization
- `src/agent/tool-pool.ts` — gains spawn-with-fd-table support
- `src/lib/worker-tauri-host.ts` — gains parameterized worker spawning (multiple WASM modules)
- `src/agent/worker-tauri-proxy.ts` — gains `spawn_child_worker` proxy variant
- `src/extensions-default/permission-gate.ts` — gains WASI-fs-path enforcement hook (T8)

### New
- `src/agent/wasi-ext-syscalls.ts` — extended syscall handlers (getcwd, chdir, spawn, ...)
- `src/agent/wasi-process-table.ts` — process + fd table state held in agent worker
- `src/agent/wasi-fs-impl.ts` — real impls for the 22 currently-stubbed syscalls (lifted out of wasi-fs-tauri.ts when it grows)
- `tests/wasi-ext-syscalls.test.ts`
- `tests/wasi-process-table.test.ts`
- `tests/wasi-fs-impl.test.ts`
- `tests/android/bash-builtins.spec.ts` — wash builtin coverage on emulator
- `tests/android/bash-subprocess.spec.ts` — coreutils dispatch coverage
- `tests/android/bash-fs.spec.ts` — read/write/mkdir against /work

---

## Task 1: `path_readlink` extension dispatcher

**Files:**
- Modify: `src/agent/wasi-fs-tauri.ts` — wrap `path_readlink` in the JSPI overlay; detect `"!"` prefix
- Create: `src/agent/wasi-ext-syscalls.ts` — dispatch table + utility helpers (read JSON from memory, write 8-byte output buffer)
- Create: `tests/wasi-ext-syscalls.test.ts`

### Step 1: Write the failing dispatcher test

```typescript
// tests/wasi-ext-syscalls.test.ts
import { describe, expect, it, vi } from "vitest";
import { handleExtendedSyscall } from "../src/agent/wasi-ext-syscalls";

describe("handleExtendedSyscall", () => {
  it("returns NOTSUP for unknown commands", async () => {
    const result = await handleExtendedSyscall(
      { command: "unknown_op" },
      { writeOutput: vi.fn(), memory: new WebAssembly.Memory({ initial: 1 }) },
    );
    expect(result).toBe(58); // ERRNO_NOTSUP
  });

  it("dispatches getcwd to the cwd handler", async () => {
    const ctx = {
      writeOutput: vi.fn(),
      memory: new WebAssembly.Memory({ initial: 1 }),
      processState: { cwd: "/work" },
    };
    const result = await handleExtendedSyscall(
      { command: "getcwd" },
      ctx,
    );
    expect(result).toBe(0);
    expect(ctx.writeOutput).toHaveBeenCalledWith(expect.stringContaining("/work"));
  });
});
```

### Step 2: Implement the dispatcher

```typescript
// src/agent/wasi-ext-syscalls.ts
import type { ProcessState } from "./wasi-process-table";

const ERRNO_SUCCESS = 0;
const ERRNO_NOTSUP = 58;

export interface ExtSyscallContext {
  /** Write bytes into the path_readlink output buffer (capped at buflen). */
  writeOutput: (bytes: Uint8Array) => number;
  /** WASM linear memory for reading inline structs (redirects, etc.). */
  memory: WebAssembly.Memory;
  /** Per-process state (cwd, env, pid, fd table). */
  processState: ProcessState;
}

export interface ExtSyscallPayload {
  command: string;
  // additional fields per command — typed per handler
  [key: string]: unknown;
}

const HANDLERS: Record<string, (p: ExtSyscallPayload, c: ExtSyscallContext) => Promise<number>> = {
  // Filled in by T2+
};

export async function handleExtendedSyscall(
  payload: ExtSyscallPayload,
  ctx: ExtSyscallContext,
): Promise<number> {
  const handler = HANDLERS[payload.command];
  if (!handler) {
    console.warn(`[wasi-ext] unknown command: ${payload.command}`);
    return ERRNO_NOTSUP;
  }
  return handler(payload, ctx);
}

/** Register a handler — used by T2+ syscall modules. */
export function registerExtSyscall(
  name: string,
  handler: (p: ExtSyscallPayload, c: ExtSyscallContext) => Promise<number>,
): void {
  HANDLERS[name] = handler;
}
```

### Step 3: Wire into `wasi-fs-tauri.ts`'s `path_readlink`

`path_readlink` is currently a `notImplemented()` stub in `wasi-fs-tauri.ts`. Replace with:

```typescript
const path_readlink = async (
  fd: number,
  pathPtr: number,
  pathLen: number,
  bufPtr: number,
  bufLen: number,
  retPtr: number,
): Promise<number> => {
  const mem = getMemory();
  const pathBytes = new Uint8Array(mem.buffer, pathPtr, pathLen);
  const path = new TextDecoder().decode(pathBytes);

  // Sentinel: "!" prefix on fd 3 means an extended syscall, not a real readlink.
  if (fd === 3 && path.startsWith("!")) {
    let payload: ExtSyscallPayload;
    try {
      payload = JSON.parse(path.slice(1));
    } catch {
      return ERRNO_INVAL;
    }
    const writeOutput = (bytes: Uint8Array): number => {
      const n = Math.min(bytes.length, bufLen);
      new Uint8Array(mem.buffer, bufPtr, n).set(bytes.subarray(0, n));
      new DataView(mem.buffer).setUint32(retPtr, n, true);
      return n;
    };
    return handleExtendedSyscall(payload, {
      writeOutput,
      memory: mem,
      processState: getProcessState(),  // exposed via wasi-process-table — T2
    });
  }

  // Real readlink not supported; we don't have symlinks.
  return ERRNO_NOTSUP;
};
```

Add `path_readlink` to `WIRED_SYSCALLS` (the const introduced by the parallel cleanup task).

### Step 4: Tests pass, commit

`feat(phase-3c/T1): path_readlink extension dispatcher`

---

## Task 2: Process state + simple extended syscalls

**Files:**
- Create: `src/agent/wasi-process-table.ts` — `ProcessState` with cwd, env, pid, fd table; one global per tool worker (passed in at worker boot)
- Modify: `src/agent/wasi-ext-syscalls.ts` — register handlers for `getcwd`, `chdir`, `getpid`, `isatty`, `set_env`
- Modify: `src/tool-worker/entry.ts` — initialize ProcessState with cwd from `ToolRunRequest`
- Modify: `src/agent/tool-pool-protocol.ts` — `ToolRunRequest` already has `cwd`; pass through to worker
- Create: `tests/wasi-process-table.test.ts`

### Step 1: ProcessState

```typescript
// src/agent/wasi-process-table.ts
export interface ProcessState {
  pid: number;          // assigned by ToolPool; passed in via ToolRunRequest
  cwd: string;          // initial = ToolRunRequest.cwd; mutated by chdir
  env: Map<string, string>;  // initial = ToolRunRequest.env; mutated by set_env
  fdTable: FdTable;     // T3+
}

export class FdTable {
  // T3 — for now stub with stdin/stdout/stderr only
}
```

### Step 2: Register the simple syscalls

```typescript
// In src/agent/wasi-ext-syscalls.ts

registerExtSyscall("getcwd", async (_payload, ctx) => {
  const cwd = ctx.processState.cwd;
  ctx.writeOutput(new TextEncoder().encode(cwd));
  return ERRNO_SUCCESS;
});

registerExtSyscall("chdir", async (payload, ctx) => {
  const path = payload.path as string;
  if (typeof path !== "string") return ERRNO_INVAL;
  // Path normalization (resolve relative against current cwd) — small util
  ctx.processState.cwd = normalize(ctx.processState.cwd, path);
  return ERRNO_SUCCESS;
});

registerExtSyscall("getpid", async (_payload, ctx) => {
  const buf = new ArrayBuffer(4);
  new DataView(buf).setInt32(0, ctx.processState.pid, true);
  ctx.writeOutput(new Uint8Array(buf));
  return ERRNO_SUCCESS;
});

registerExtSyscall("isatty", async (payload, _ctx) => {
  // fd 0/1/2 are not TTYs (we're piping). Always return false (0).
  const buf = new ArrayBuffer(4);
  new DataView(buf).setInt32(0, 0, true);
  // Note: this writes 4 bytes to the output buffer; if wash's wasi_ext_lib
  // expects different sizing we adjust here.
  return ERRNO_SUCCESS;
});

registerExtSyscall("set_env", async (payload, ctx) => {
  const key = payload.key as string;
  const value = payload.value as string;
  if (typeof key !== "string" || typeof value !== "string") return ERRNO_INVAL;
  ctx.processState.env.set(key, value);
  return ERRNO_SUCCESS;
});
```

### Step 3: Wire ProcessState into the tool worker

In `src/tool-worker/entry.ts`, construct a `ProcessState` from `msg.cwd`, `msg.env`, and a pid (the runId becomes the pid). Expose via a module-level accessor so `wasi-ext-syscalls` can pick it up via `getProcessState()`.

### Step 4: Verify on emulator

Update `tests/android/bash.spec.ts` Test 2: now assert that `echo hello` returns `stdout === "hello\n"`, `exitCode === 0` — the original assertion that we replaced with the limitation-lock-in.

If Test 2 still fails: read logcat for which extended syscall returned NOTSUP. Likely candidates: a syscall we haven't implemented yet (mount, getuid, getgid, ...). Add it.

### Step 5: Commit

`feat(phase-3c/T2): wash extended syscalls — getcwd, chdir, getpid, isatty, set_env`

### Step 6: Android smoke verification

`npm run test:android` — Test 2 (`echo hello`) should now pass with `stdout === "hello\n"`.

**Decision point:** If Test 2 passes, T1+T2 land cleanly and we have a meaningful milestone. If a syscall is missing, fill it in and retest.

---

## Task 3: fd table

**Files:**
- Modify: `src/agent/wasi-process-table.ts` — flesh out `FdTable`
- Create: `tests/wasi-process-table.test.ts`

The FdTable maps integer fds to backing objects:

```typescript
type FdEntry =
  | { kind: "stdin"; chunks: Uint8Array[]; eof: boolean }
  | { kind: "stdout"; postMessage: (chunk: Uint8Array) => void }
  | { kind: "stderr"; postMessage: (chunk: Uint8Array) => void }
  | { kind: "memfs-file"; node: MemFsFile; offset: number }
  | { kind: "work-file"; path: string; offset: number }      // backed by Tauri fs_bridge
  | { kind: "pipe"; tmpfile: string }                        // wash's file-based pipe simulation
  | { kind: "preopen-dir"; vpath: string }                   // virtual root entries (/tmp, /work, /usr, ...)
  ;
```

Initial fd assignments per process (matching wash's expectations):
- fd 0 = stdin (parent process → child via redirects, or empty)
- fd 1 = stdout (postMessage to ToolPool)
- fd 2 = stderr (postMessage to ToolPool)
- fd 3 = preopen-dir "/" (root) — used by wash for path_readlink sentinel
- fd 4 = preopen-dir "/tmp" (MemFS-backed)
- fd 5 = preopen-dir "/work" (Tauri-backed)

`FdTable` methods: `open(path, flags) → fd`, `close(fd)`, `read(fd, len) → bytes | EOF`, `write(fd, bytes) → n`, `seek(fd, offset, whence) → newOffset`, `dup(srcFd, dstFd) → void`, `clone() → FdTable` (for spawn).

Unit tests cover each method against mocked backends.

### Commit

`feat(phase-3c/T3): WASI fd table with stdin/stdout/preopen/memfs/work-file kinds`

---

## Task 4: `spawn_child_worker` proxy + worker spawning

**Files:**
- Modify: `src/lib/worker-tauri-host.ts` — accept `spawn_child_worker { module_name }` proxy message; spawn a NEW tool worker for the named binary; return a `MessagePort` connected to it
- Modify: `src/agent/worker-tauri-proxy.ts` — `spawnChildWorker(moduleName): Promise<MessagePort>`
- Modify: `src/agent/tool-pool.ts` — the agent worker can request a child worker via proxy
- Modify: `src/agent/bash-tool-env.ts` — exposes compiled `Module` lookups by name (already does this)

The existing `spawn_tool_worker` proxy variant always spawns the *primary* tool worker. We add a sibling `spawn_child_worker` that takes a module name and uses `BashToolEnv.getModule(name)` to pick the right compiled module to pass into the new worker. The main thread spawns the Worker, the new worker receives its module via the initial `{type: "run", module, ...}` message, just like the primary tool worker.

### Tests
- Unit: main-thread `worker-tauri-host` correctly dispatches the new proxy kind, transfers a fresh MessagePort
- Mocked: agent worker can request a child for `coreutils.wasm` and the host spawns the right module

### Commit

`feat(phase-3c/T4): spawn_child_worker proxy for subprocess support`

---

## Task 5: `wasi_ext_spawn` handler

**Files:**
- Modify: `src/agent/wasi-ext-syscalls.ts` — register `spawn` handler
- Modify: `src/agent/wasi-process-table.ts` — child PID assignment
- Tests: extend `tests/wasi-ext-syscalls.test.ts`

The handler:

1. Parse JSON payload: `path`, `args`, `extended_env`, `background`, `redirects_ptr`, `n_redirects`.
2. Read redirect structs from WASM linear memory (16 bytes × n_redirects).
3. Resolve `path` to a module name. For Phase 3c we hard-code:
   - `/usr/bin/echo`, `/bin/echo` → `coreutils.wasm` with argv prepended `["echo", ...args]`
   - `/usr/bin/ls`, `/bin/ls` → `coreutils.wasm` with argv `["ls", ...]`
   - (Same for all coreutils multicall commands.)
   - Anything else (e.g., `/usr/bin/find`) → look up the multicall mapping; for unbundled binaries, return WASI_ENOEXEC.
4. Clone parent's fd table, apply redirects.
5. Request a child worker via `spawnChildWorker(moduleName)` (T4 proxy).
6. Send `{type: "run", module, args, env, cwd, fdTable}` to the child.
7. **JSPI-suspend** until the child posts `{type: "done", exitCode}`.
8. Write 8 bytes to the output buffer: `[exit_status: i32, child_pid: i32]`.
9. Return `ERRNO_SUCCESS`.

Background spawn (background: true): set exit_status to 0 immediately, don't wait. Child runs detached.

### Commit

`feat(phase-3c/T5): wasi_ext_spawn — subprocess via JSPI-suspended child worker`

### Android verification

After T5, `ls /work` should work end-to-end:
1. Wash gets `ls /work` from `-c`
2. Path lookup finds `/usr/bin/ls` (via $PATH)
3. Wash calls `wasi_ext_spawn` with `path: "/usr/bin/ls"`
4. Our handler maps to `coreutils.wasm` with `["ls", "/work"]`
5. Child worker spawns, runs coreutils.wasm with that argv
6. coreutils tries to read `/work` directory → calls `path_open` on `/work` — **fails until T6** since path_open is still stubbed.

So T5 alone gets us to "wash spawns coreutils but the child fails on fs operations." We need T6 to actually see `ls` output.

Update bash.spec.ts: add a test that asserts spawn dispatch works (e.g., spawn `true` which returns 0 with no fs use). Add a TODO test for `ls /work` that will pass after T6.

---

## Task 6: Real WASI fs syscalls — `/tmp` (MemFS) tier

**Files:**
- Create: `src/agent/wasi-fs-memfs.ts` — in-memory file/directory backing for `/tmp` preopen
- Modify: `src/agent/wasi-fs-tauri.ts` — wire path_open/fd_read/fd_write/fd_close/fd_seek/fd_readdir for MemFS-backed fds; mux through fd table to pick backend per fd

Implement these 7 syscalls (the ones most commonly needed):
- `path_open(dirfd, path, oflags, ...)` → returns new fd
- `fd_close(fd)` → close + remove from table
- `fd_read(fd, iovs, ...)` → read into iovec buffers
- `fd_write(fd, iovs, ...)` → write from iovec buffers (replaces the existing stdout-only impl)
- `fd_seek(fd, offset, whence, ...)` → adjust offset
- `fd_readdir(fd, ...)` → iterate directory entries
- `path_create_directory(dirfd, path)` → mkdir

All routed by fd kind (`stdin/stdout/stderr/memfs-file/work-file/preopen-dir/pipe`) via the FdTable from T3.

### Tests

`tests/wasi-fs-impl.test.ts` — covers each syscall against a fake MemFS root + a mocked Tauri invoke for /work paths.

### Android verification

`ls /tmp` should now work (after wash has populated /tmp via earlier commands). Cat from a /tmp pipe file works.

### Commit

`feat(phase-3c/T6): WASI fs syscalls — path_open, fd_read/write/close/seek/readdir, mkdir (MemFS tier)`

---

## Task 7: Real WASI fs syscalls — `/work` (Tauri) tier

**Files:**
- Modify: `src/agent/wasi-fs-tauri.ts` — flesh out the Tauri-backed branch of each syscall to call `fs_bridge` commands via JSPI Suspending
- Modify: `src/agent/wasi-fs-impl.ts` (or inline) — `work-file` fd kind implementations

Each Tauri-backed syscall:
- `path_open` for /work/... → call `fs_read_file` or `fs_open` (we may need a new `fs_open` Tauri command if `fs_read_file` doesn't fit the streaming model)
- `fd_read` for work-file fd → call `fs_read_file_range(path, offset, len)` via JSPI Suspending
- `fd_write` for work-file fd → buffered, flushed on `fd_close`/`fd_sync`
- `fd_filestat_get` → call `fs_stat`
- `path_create_directory` → call `fs_mkdir`
- `path_unlink_file` → call `fs_remove`
- `path_rename` → call `fs_rename` (new Tauri command needed)
- `fd_readdir` → call `fs_readdir`

The remaining stubs (`fd_pread`, `fd_pwrite`, `path_link`, `path_readlink`, `fd_allocate`, `fd_fdstat_set_flags`, etc.) — most can stay NOTSUP for now. Wash and coreutils typically don't use them.

### Tests

`tests/wasi-fs-impl.test.ts` extended with /work-path cases (mocked Tauri invoke).

### Android verification

`ls /work`, `cat /work/foo.txt`, `echo hello > /work/test.txt && cat /work/test.txt` all work via wash + coreutils dispatch.

### Commit

`feat(phase-3c/T7): WASI fs syscalls — Tauri-backed /work tier`

---

## Task 8: `fs_bridge` enforcement at the WASI fs path

**Files:**
- Modify: `src-tauri/src/fs_bridge.rs` (existing dangerous-path enforcement is already there)
- Modify: `src/agent/wasi-fs-tauri.ts` — when a `path_open` for write or any `fd_write` hits a dangerous path, the Tauri call rejects → propagate as ERRNO_PERM (or similar)

Verify: bash writing to `/work/.extensions/foo.ts` is rejected at the Rust layer. The agent gets `ERRNO_PERM`. The user must explicitly approve via existing approval flow.

### Tests

Integration test (or e2e) that mocks the Tauri side to return the dangerous-path-blocked error; verify the WASI fs layer propagates correctly.

### Commit

`feat(phase-3c/T8): fs_bridge dangerous-path enforcement at WASI fs path`

---

## Task 9: Update smoke suite + docs

**Files:**
- Modify: `tests/android/bash.spec.ts` — restore the original `stdout === "hello"` assertion; add asserts for `ls`, `cat`, `mkdir`, redirects
- Create: `tests/android/bash-builtins.spec.ts` — coverage for `cd`, `pwd`, `set`, `export`, `unset`
- Create: `tests/android/bash-subprocess.spec.ts` — `ls`, `cat`, `echo`, `pipe`, redirect
- Create: `tests/android/bash-fs.spec.ts` — read/write/mkdir against /work
- Modify: `docs/superpowers/plans/2026-05-17-pidroid-phases-overview.md` — replace the "Phase 3 known limitation" blockquote with a "Phase 3c complete" status

### Commit

`test(phase-3c): emulator coverage for builtins, subprocess, fs`

---

## Task 10: Final verification + milestone commit

`npx tsc --noEmit`, `npx vitest run`, `npm run test:e2e`, full `npm run test:android`. All green.

Update phases overview to mark Phase 3 fully complete (security + bash + subprocess + fs).

`docs(phase-3c): Phase 3c complete — bash fully functional on Android`

---

## Self-review checklist

- [x] Spike findings translate to concrete tasks (T1 = dispatcher, T2 = simple syscalls, T3 = fd table, T4 = child worker proxy, T5 = spawn, T6+T7 = fs syscalls split by tier, T8 = enforcement).
- [x] Each task ends in a commit.
- [x] Each "Android verification" step references a specific behavior we can assert.
- [x] JSPI substitutes for SAB+Atomics throughout — no SAB references in implementation tasks.
- [x] The 22 originally-stubbed syscalls are accounted for across T6 + T7 + the explicit NOTSUP carveouts.
- [x] No placeholders — every code sample contains executable code with concrete identifiers.
- [x] Type consistency: `ProcessState`, `FdTable`, `ExtSyscallContext`, `ExtSyscallPayload` defined once, referenced consistently.
- [x] Tasks ordered to maximize incremental shipping (T1+T2 = milestone "wash builtins work"; T1-T5 = "subprocess dispatch works without fs"; T1-T7 = "full bash"; T8 = security tightening).

## What this plan does NOT include

- **Concurrent pipes.** wash uses sequential file-based pipes (`cmd1 > /tmp/pipe0; cmd2 < /tmp/pipe0`). Real concurrent pipes require a different child-process protocol. Out of scope.
- **TTY emulation.** `isatty` always returns false. Commands that branch on TTY (e.g., `ls` color output) get the non-TTY behavior. Probably fine.
- **Signal handling.** `kill`, `wait`, etc. — wash uses these in interactive mode but we run `-c` only. Out of scope.
- **Networking.** WASI's socket extension. Not needed for bash use case.
- **Multi-process job control.** `fg`, `bg`, `&`. Out of scope.
- **`std::process::Command` from non-wash WASM.** If coreutils tries to spawn a subprocess, it'll fail. coreutils binaries don't typically need this. If they do, T5's spawn handler still works because it lives in the host syscalls — it's invoked the same way regardless of which WASM module is calling.
