// src/agent/wasi-ext-syscalls-impl.ts
//
// Phase 3c/T2 — Register simple extended syscall handlers.
//
// Each handler is registered via registerExtSyscall (side-effect on import).
// Importing this module is sufficient — no explicit call needed.
//
// JSON payload field names are taken verbatim from wasi_ext_lib.c
// (https://github.com/antmicro/wasi_ext_lib):
//   - getcwd:  no extra fields (buf_len is ignored; we write into the output buffer directly)
//   - chdir:   { dir: string }       — NOT "path"
//   - getpid:  {}                    — empty object
//   - isatty:  { fd: number }        — fd present but we always return 0 (not a TTY)
//   - set_env: { key: string, value?: string }

import {
  registerExtSyscall,
  ERRNO_SUCCESS,
} from "./wasi-ext-syscalls";

import { normalizePath, setCwd } from "./wasi-process-table";

// WASI errno — invalid argument
const ERRNO_INVAL = 28;

// ---------------------------------------------------------------------------
// getcwd
// ---------------------------------------------------------------------------

registerExtSyscall("getcwd", async (_payload, ctx) => {
  const cwd = ctx.processState.cwd;
  const bytes = new TextEncoder().encode(cwd);
  ctx.writeOutput(bytes);
  return ERRNO_SUCCESS;
});

// ---------------------------------------------------------------------------
// chdir
// ---------------------------------------------------------------------------

registerExtSyscall("chdir", async (payload, ctx) => {
  // wasi_ext_lib uses the field name "dir", not "path".
  const dir = payload["dir"];
  if (typeof dir !== "string") {
    console.warn(`[wasi-ext] chdir: missing or non-string "dir" field (got ${JSON.stringify(dir)})`);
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

registerExtSyscall("getpid", async (_payload, ctx) => {
  const buf = new ArrayBuffer(4);
  new DataView(buf).setInt32(0, ctx.processState.pid, true /* little-endian */);
  ctx.writeOutput(new Uint8Array(buf));
  return ERRNO_SUCCESS;
});

// ---------------------------------------------------------------------------
// isatty
// ---------------------------------------------------------------------------

registerExtSyscall("isatty", async (_payload, ctx) => {
  // We're not a TTY — we pipe. Always return 0 (false).
  // wasi_ext_lib passes { fd: number } but we don't need it.
  const buf = new ArrayBuffer(4);
  new DataView(buf).setInt32(0, 0, true /* little-endian */);
  ctx.writeOutput(new Uint8Array(buf));
  return ERRNO_SUCCESS;
});

// ---------------------------------------------------------------------------
// set_env
// ---------------------------------------------------------------------------

registerExtSyscall("set_env", async (payload, ctx) => {
  const key = payload["key"];
  const value = payload["value"];
  if (typeof key !== "string") {
    console.warn(`[wasi-ext] set_env: missing or non-string "key" field (got ${JSON.stringify(key)})`);
    return ERRNO_INVAL;
  }
  if (value === undefined || value === null) {
    // Unset: wasi_ext_lib omits "value" to signal deletion.
    ctx.processState.env.delete(key);
    return ERRNO_SUCCESS;
  }
  if (typeof value !== "string") {
    console.warn(`[wasi-ext] set_env: non-string "value" field (got ${JSON.stringify(value)})`);
    return ERRNO_INVAL;
  }
  ctx.processState.env.set(key, value);
  return ERRNO_SUCCESS;
});
