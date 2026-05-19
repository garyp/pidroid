// src/agent/wasi-ext-syscalls-impl.ts
//
// Phase 3c/T2 — Register simple extended syscall handlers.
//
// Each handler is registered via registerExtSyscall (side-effect on import).
// Importing this module is sufficient — no explicit call needed.
//
// === wasi_ext_lib two-level JSON protocol ===
//
// wasi_ext_lib.c uses a two-level JSON encoding:
//
//   1. Command-level JSON (inner): built by each wasi_ext_* function, e.g.
//      {"dir": "/work"}  for chdir
//      {"key": "FOO", "value": "bar"} for set_env
//
//   2. __syscall wrapper (outer): wraps the inner JSON as a WASM memory blob.
//      The outer JSON (the path_readlink path string) always looks like:
//        {"command": "chdir", "buf_len": 19, "buf_ptr": "0x176930"}
//      where buf_ptr is a hex pointer into WASM linear memory and buf_len is
//      the byte length of the inner JSON string at that address.
//
// Handlers receive the OUTER JSON as `payload`. To read command-specific args
// they must call `readInnerArgs(payload, ctx)` to decode the inner JSON.
//
// Exception: some commands (getpid, isatty) pass an empty or trivial inner
// JSON and their handlers ignore inner args entirely.

import {
  registerExtSyscall,
  ERRNO_SUCCESS,
  type ExtSyscallPayload,
  type ExtSyscallContext,
} from "./wasi-ext-syscalls";

import { normalizePath, setCwd, type FdTable } from "./wasi-process-table";
import { resolveToModule } from "./coreutils-dispatch";
import type { ToolRunRequest, ToolWorkerMessage } from "./tool-pool-protocol";

// WASI errno — invalid argument
const ERRNO_INVAL = 28;

// ---------------------------------------------------------------------------
// readInnerArgs: decode the inner command-specific JSON from WASM memory
// ---------------------------------------------------------------------------

/**
 * Decode the inner args JSON from the WASM linear memory blob described by
 * `payload.buf_ptr` (hex address string) and `payload.buf_len` (byte count).
 *
 * Returns the parsed object, or null if the payload lacks the expected fields
 * or the JSON is malformed (with a console.warn for diagnostics).
 */
function readInnerArgs(
  payload: ExtSyscallPayload,
  ctx: ExtSyscallContext,
): Record<string, unknown> | null {
  const bufPtrStr = payload["buf_ptr"];
  const bufLen = payload["buf_len"];

  if (typeof bufPtrStr !== "string" || typeof bufLen !== "number") {
    console.warn(
      `[wasi-ext] ${payload.command}: missing buf_ptr/buf_len in outer payload: ` +
        JSON.stringify({ buf_ptr: bufPtrStr, buf_len: bufLen }),
    );
    return null;
  }

  const bufPtr = parseInt(bufPtrStr, 16);
  if (isNaN(bufPtr) || bufLen <= 0) {
    console.warn(`[wasi-ext] ${payload.command}: invalid buf_ptr=${bufPtrStr} or buf_len=${bufLen}`);
    return null;
  }

  const mem = new Uint8Array(ctx.memory.buffer, bufPtr, bufLen);
  const innerJson = new TextDecoder().decode(mem);

  try {
    return JSON.parse(innerJson) as Record<string, unknown>;
  } catch (err) {
    console.warn(
      `[wasi-ext] ${payload.command}: failed to parse inner JSON: ` +
        `${(err as Error).message} — raw: ${innerJson.slice(0, 128)}`,
    );
    return null;
  }
}

// ---------------------------------------------------------------------------
// getcwd
// ---------------------------------------------------------------------------
// Inner JSON: {"buf_len": N}  (output goes into the path_readlink output buf)

registerExtSyscall("getcwd", async (_payload, ctx) => {
  const cwd = ctx.processState.cwd;
  const bytes = new TextEncoder().encode(cwd);
  ctx.writeOutput(bytes);
  return ERRNO_SUCCESS;
});

// ---------------------------------------------------------------------------
// chdir
// ---------------------------------------------------------------------------
// Inner JSON: {"dir": "/new/path"}

registerExtSyscall("chdir", async (payload, ctx) => {
  const inner = readInnerArgs(payload, ctx);
  if (inner === null) return ERRNO_INVAL;

  const dir = inner["dir"];
  if (typeof dir !== "string") {
    console.warn(`[wasi-ext] chdir: missing or non-string "dir" in inner args (got ${JSON.stringify(dir)})`);
    return ERRNO_INVAL;
  }
  try {
    setCwd(ctx.processState, normalizePath(ctx.processState.cwd, dir));
    return ERRNO_SUCCESS;
  } catch (err) {
    console.warn(`[wasi-ext] chdir failed: ${(err as Error).message}`);
    return ERRNO_INVAL;
  }
});

// ---------------------------------------------------------------------------
// getpid
// ---------------------------------------------------------------------------
// Inner JSON: {}  (empty — no args needed)

registerExtSyscall("getpid", async (_payload, ctx) => {
  const buf = new ArrayBuffer(4);
  new DataView(buf).setInt32(0, ctx.processState.pid, true /* little-endian */);
  ctx.writeOutput(new Uint8Array(buf));
  return ERRNO_SUCCESS;
});

// ---------------------------------------------------------------------------
// isatty
// ---------------------------------------------------------------------------
// Inner JSON: {"fd": N}  — fd is present but we always return 0 (not a TTY)

registerExtSyscall("isatty", async (_payload, ctx) => {
  // We're not a TTY — we pipe. Always return 0 (false).
  const buf = new ArrayBuffer(4);
  new DataView(buf).setInt32(0, 0, true /* little-endian */);
  ctx.writeOutput(new Uint8Array(buf));
  return ERRNO_SUCCESS;
});

// ---------------------------------------------------------------------------
// set_env
// ---------------------------------------------------------------------------
// Inner JSON: {"key": "FOO", "value": "bar"}  (omit "value" to unset)

registerExtSyscall("set_env", async (payload, ctx) => {
  const inner = readInnerArgs(payload, ctx);
  if (inner === null) return ERRNO_INVAL;

  const key = inner["key"];
  const value = inner["value"];

  if (typeof key !== "string") {
    console.warn(`[wasi-ext] set_env: missing or non-string "key" in inner args (got ${JSON.stringify(key)})`);
    return ERRNO_INVAL;
  }
  if (value === undefined || value === null) {
    // Unset: wasi_ext_lib omits "value" to signal deletion.
    ctx.processState.env.delete(key);
    return ERRNO_SUCCESS;
  }
  if (typeof value !== "string") {
    console.warn(`[wasi-ext] set_env: non-string "value" in inner args (got ${JSON.stringify(value)})`);
    return ERRNO_INVAL;
  }
  ctx.processState.env.set(key, value);
  return ERRNO_SUCCESS;
});

// ---------------------------------------------------------------------------
// spawn
// ---------------------------------------------------------------------------
// Inner JSON (from wasi_ext_lib.c wasi_ext_spawn):
//   { "path": "/usr/bin/echo", "args": ["hello"], "extended_env": {...},
//     "background": false, "redirects_ptr": 0xNNNN, "n_redirects": N }
//
// Redirect struct layout (16 bytes each in WASM linear memory):
//   bytes  0-3:  data union (path_ptr: u32 OR fd_src: i32) — little-endian
//   bytes  4-7:  data union second field (path_len: u32 OR padding)
//   bytes  8-11: fd_dst (i32) — little-endian
//   bytes 12-15: type (i32 enum) — little-endian
//     0=READ, 1=WRITE, 2=APPEND, 3=READWRITE, 4=PIPEIN, 5=PIPEOUT,
//     6=DUPLICATE, 7=CLOSE
//
// Output: 8 bytes — [exit_status: i32, child_pid: i32] little-endian.

/** WASI errno: no such file or executable */
const ERRNO_NOEXEC = 8;

/** Redirect type enum (mirrors wasi_ext_lib.h RedirectType) */
const REDIRECT_READ = 0;
const REDIRECT_WRITE = 1;
const REDIRECT_APPEND = 2;
const REDIRECT_READWRITE = 3;
const REDIRECT_PIPEIN = 4;
const REDIRECT_PIPEOUT = 5;
const REDIRECT_DUPLICATE = 6;
const REDIRECT_CLOSE = 7;

/** Redirect struct size in bytes (8-byte data union + 4-byte fd_dst + 4-byte type). */
const REDIRECT_STRUCT_SIZE = 16;

/**
 * Read redirect structs from WASM linear memory and apply them to `childFds`.
 *
 * Only fd-based redirect types are supported in T5 (PIPEIN, PIPEOUT,
 * DUPLICATE, CLOSE). Path-based types (READ, WRITE, APPEND, READWRITE)
 * require T6 path_open — they are skipped with a warning.
 */
function applyRedirects(
  childFds: FdTable,
  redirectsPtr: number,
  nRedirects: number,
  memory: WebAssembly.Memory,
): void {
  const view = new DataView(memory.buffer);
  for (let i = 0; i < nRedirects; i++) {
    const base = redirectsPtr + i * REDIRECT_STRUCT_SIZE;
    const dataDword0 = view.getUint32(base, true);     // path_ptr OR fd_src
    // dataDword1 (bytes 4-7) = path_len for path redirects; padding for fd redirects
    const fdDst = view.getInt32(base + 8, true);
    const type = view.getInt32(base + 12, true);

    switch (type) {
      case REDIRECT_PIPEIN:
      case REDIRECT_PIPEOUT:
      case REDIRECT_DUPLICATE: {
        // fd_src is in dataDword0
        const fdSrc = dataDword0;
        try {
          childFds.dup(fdSrc, fdDst);
        } catch (err) {
          console.warn(`[wasi-ext] spawn redirect: dup(${fdSrc} → ${fdDst}) failed: ${(err as Error).message}`);
        }
        break;
      }
      case REDIRECT_CLOSE: {
        if (childFds.has(fdDst)) {
          try {
            childFds.close(fdDst);
          } catch (err) {
            console.warn(`[wasi-ext] spawn redirect: close(${fdDst}) failed: ${(err as Error).message}`);
          }
        }
        break;
      }
      case REDIRECT_READ:
      case REDIRECT_WRITE:
      case REDIRECT_APPEND:
      case REDIRECT_READWRITE: {
        // Path-based redirect — requires T6 path_open. Skip for now.
        console.warn(`[wasi-ext] spawn redirect: path-based redirect type ${type} on fd_dst=${fdDst} — skipped (T6)`);
        break;
      }
      default:
        console.warn(`[wasi-ext] spawn redirect: unknown type ${type} — skipped`);
    }
  }
}

registerExtSyscall("spawn", async (payload, ctx) => {
  // Read the outer payload (wasi_ext_lib always uses the two-level protocol,
  // but spawn puts its args directly in the outer JSON rather than in a
  // separately-pointed inner buffer — the outer JSON is the spawn args).
  //
  // However, wasi_ext_lib.c's __syscall always wraps in the outer envelope:
  //   {"command":"spawn","buf_len":N,"buf_ptr":"0xNNNN"}
  // with the ACTUAL spawn args in the inner buffer at buf_ptr.
  // Read the inner args to get path, args, etc.
  const inner = readInnerArgs(payload, ctx);
  if (inner === null) {
    console.warn("[wasi-ext] spawn: failed to read inner args");
    return ERRNO_INVAL;
  }

  const path = inner["path"];
  if (typeof path !== "string") {
    console.warn(`[wasi-ext] spawn: missing or non-string "path" (got ${JSON.stringify(path)})`);
    return ERRNO_INVAL;
  }

  const userArgs = Array.isArray(inner["args"]) ? (inner["args"] as unknown[]).map(String) : [];
  const extendedEnv = (inner["extended_env"] as Record<string, string> | undefined) ?? {};
  const background = Boolean(inner["background"]);
  const redirectsPtr = typeof inner["redirects_ptr"] === "number" ? (inner["redirects_ptr"] as number) : 0;
  const nRedirects = typeof inner["n_redirects"] === "number" ? (inner["n_redirects"] as number) : 0;

  console.log(`[wasi-ext] spawn: path=${path} args=${JSON.stringify(userArgs)} background=${background} n_redirects=${nRedirects}`);

  // Resolve path → WASM module.
  const resolved = resolveToModule(path);
  if (resolved === null) {
    console.warn(`[wasi-ext] spawn: no module found for path "${path}" — ERRNO_NOEXEC`);
    // Write exit_status=ERRNO_NOEXEC, child_pid=0 to output buffer.
    const out = new ArrayBuffer(8);
    const dv = new DataView(out);
    dv.setInt32(0, ERRNO_NOEXEC, true);
    dv.setInt32(4, 0, true);
    ctx.writeOutput(new Uint8Array(out));
    return ERRNO_SUCCESS; // The handler succeeded; spawn itself reported NOEXEC via exit_status.
  }

  const { moduleName, argv0 } = resolved;
  const childArgs = [argv0, ...userArgs];

  // Clone parent's fd table and apply redirects.
  const childFds = ctx.processState.fdTable.clone();
  if (nRedirects > 0 && redirectsPtr !== 0) {
    applyRedirects(childFds, redirectsPtr, nRedirects, ctx.memory);
  }

  // Build child env by merging parent env with extended_env from the spawn call.
  const childEnv: Record<string, string> = {};
  for (const [k, v] of ctx.processState.env) {
    childEnv[k] = v;
  }
  for (const [k, v] of Object.entries(extendedEnv)) {
    childEnv[k] = v;
  }

  // Background spawn: start child and return immediately with exit_status=0.
  if (background) {
    spawnAndRunChild(moduleName, childArgs, childEnv, ctx.processState.cwd).catch((err: unknown) => {
      console.warn(`[wasi-ext] spawn: background child failed: ${(err as Error).message}`);
    });
    const out = new ArrayBuffer(8);
    new DataView(out).setInt32(0, 0, true); // exit_status = 0
    ctx.writeOutput(new Uint8Array(out));
    return ERRNO_SUCCESS;
  }

  // Foreground spawn: JSPI-suspend until child exits.
  let exitCode: number;
  try {
    exitCode = await spawnAndRunChild(moduleName, childArgs, childEnv, ctx.processState.cwd);
  } catch (err: unknown) {
    console.error(`[wasi-ext] spawn: child worker error: ${(err as Error).message}`);
    // Treat a crash as exit code 1 rather than bubbling to the parent.
    exitCode = 1;
  }

  const out = new ArrayBuffer(8);
  const dv = new DataView(out);
  dv.setInt32(0, exitCode, true);    // exit_status
  dv.setInt32(4, 0, true);           // child_pid (synthetic; 0 is fine for now)
  ctx.writeOutput(new Uint8Array(out));
  return ERRNO_SUCCESS;
});

// ---------------------------------------------------------------------------
// spawnAndRunChild — internal helper
// ---------------------------------------------------------------------------

/**
 * Ask the main thread to spawn a child tool worker, send it a "run" message
 * for the named module + args, and await the "done" response.
 *
 * Returns the child's exit code.
 *
 * Rejects if the child worker fails to load or crashes before sending "done".
 */
async function spawnAndRunChild(
  moduleName: string,
  args: string[],
  env: Record<string, string>,
  cwd: string,
): Promise<number> {
  const port = await spawnChildWorker(moduleName);

  return new Promise<number>((resolve, reject) => {
    // The child tool worker sends ToolWorkerMessage objects over this port.
    port.onmessage = (ev: MessageEvent) => {
      const msg = ev.data as ToolWorkerMessage;
      switch (msg.type) {
        case "done":
          port.close();
          resolve(msg.exitCode);
          break;
        case "crashed":
          port.close();
          reject(new Error(`child worker crashed: ${msg.error}`));
          break;
        // stdout/stderr from child: buffer is discarded for now.
        // TODO(phase-3c/T5): forward stdout/stderr to parent's fd table write().
        case "stdout":
        case "stderr":
          // For T5 the child stdout/stderr is swallowed. The parent's
          // stdout/stderr fds were shared via the cloned fd table, so the
          // child's ConsoleStdout in entry.ts posts directly to us here.
          // But since the child uses its own post() targeting its own runId,
          // those messages go nowhere. T6 will wire up proper fd forwarding.
          break;
      }
    };

    port.start();

    // We need to get the WebAssembly.Module for moduleName. The module was
    // compiled by BashToolEnv.initialize() in the agent worker and is not
    // directly accessible from this module scope. We retrieve it via the
    // global bash tool env module cache.
    //
    // On Android, BashToolEnv stores modules in the agent worker's module-
    // level Map. We access it via the globally-exported getModuleForSpawn()
    // accessor (see worker.ts). If it returns undefined (e.g. the module
    // failed to load at boot), we reject immediately.
    const wasmModule = getModuleForSpawn(moduleName);
    if (wasmModule === undefined) {
      port.close();
      reject(new Error(`[wasi-ext] spawn: module "${moduleName}" not loaded in BashToolEnv`));
      return;
    }

    // Build a minimal ToolRunRequest for the child.
    const runMsg: ToolRunRequest = {
      type: "run",
      runId: `child-${Date.now()}`,
      module: wasmModule,
      args,
      env,
      stdin: new Uint8Array(0),
      cwd,
      preopens: { "/": "memfs", "/tmp": "memfs", "/work": "tauri" },
    };

    port.postMessage(runMsg);
  });
}

// ---------------------------------------------------------------------------
// Module accessor for BashToolEnv
// ---------------------------------------------------------------------------

// The WASM modules are compiled in the agent worker (worker.ts) by BashToolEnv.
// We need to access them from the spawn handler. Rather than threading the
// BashToolEnv instance through every call, we expose a global registration
// function that worker.ts calls after BashToolEnv.initialize() completes.

let _getModule: ((name: string) => WebAssembly.Module | undefined) | null = null;

/**
 * Register the module accessor from the agent worker.
 *
 * worker.ts calls this after BashToolEnv.initialize() so the spawn handler
 * can retrieve compiled modules by name without depending on BashToolEnv
 * directly (which lives in the agent worker scope, not in this module).
 */
export function registerModuleAccessor(
  fn: (name: string) => WebAssembly.Module | undefined,
): void {
  _getModule = fn;
}

/**
 * Retrieve a compiled WASM module by name for use in spawn.
 *
 * Returns undefined if the module wasn't loaded (BashToolEnv reported a load
 * failure at boot) or if the accessor hasn't been registered yet.
 */
function getModuleForSpawn(name: string): WebAssembly.Module | undefined {
  if (_getModule === null) {
    console.warn("[wasi-ext] spawn: module accessor not registered — was registerModuleAccessor called?");
    return undefined;
  }
  return _getModule(name);
}

// ---------------------------------------------------------------------------
// spawnChildWorker registration
// ---------------------------------------------------------------------------

// We do NOT import spawnChildWorker directly from worker-tauri-proxy because
// that module references `self` at module scope, which breaks in the Node/vitest
// test environment. Instead, worker.ts registers the function here after boot.

let _spawnChildWorker: ((moduleName: string) => Promise<MessagePort>) | null = null;

/**
 * Register the spawnChildWorker function from the agent worker.
 *
 * worker.ts calls this after the worker proxy is set up (at import time of
 * worker-tauri-proxy). This avoids a static import of worker-tauri-proxy
 * which would fail in the Node test environment due to `self` references.
 */
export function registerSpawnChildWorker(
  fn: (moduleName: string) => Promise<MessagePort>,
): void {
  _spawnChildWorker = fn;
}

/**
 * Spawn a child worker, using the registered function.
 * Throws if registerSpawnChildWorker has not been called.
 */
async function spawnChildWorker(moduleName: string): Promise<MessagePort> {
  if (_spawnChildWorker === null) {
    throw new Error(
      "[wasi-ext] spawn: spawnChildWorker not registered — was registerSpawnChildWorker called?",
    );
  }
  return _spawnChildWorker(moduleName);
}
