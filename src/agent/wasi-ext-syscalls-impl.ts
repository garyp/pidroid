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

import { normalizePath, setCwd } from "./wasi-process-table";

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
