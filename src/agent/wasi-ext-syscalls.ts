// src/agent/wasi-ext-syscalls.ts
//
// Extended syscall dispatcher for Phase 3c.
//
// Every custom wash syscall tunnels through wasi_snapshot_preview1.path_readlink
// on fd 3 with a "!" prefix on the path string. The JSON payload contains a
// "command" field that names the operation. This module provides the dispatch
// table and registration helper; concrete handlers are registered by T2+.
//
// JSPI context: path_readlink is wrapped with WebAssembly.Suspending in the
// production overlay (WIRED_SYSCALLS in wasi-fs-tauri.ts), so handlers may
// freely await async work — JSPI handles the WASM suspension transparently.

import type { ProcessState } from "./wasi-process-table";

// ---------------------------------------------------------------------------
// WASI errno constants
// ---------------------------------------------------------------------------

/** WASI errno — success */
const ERRNO_SUCCESS = 0;
/** WASI errno — operation not supported */
const ERRNO_NOTSUP = 58;

// Re-export ERRNO_SUCCESS for handler modules that don't want to redeclare it.
export { ERRNO_SUCCESS, ERRNO_NOTSUP };

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

export interface ExtSyscallContext {
  /** Write bytes into the path_readlink output buffer (capped at bufLen). */
  writeOutput: (bytes: Uint8Array) => number;
  /** WASM linear memory — handlers use this to read inline structs (redirects, etc.). */
  memory: WebAssembly.Memory;
  /** Per-process state (cwd, env, pid). T2 populates this; T1 passes it through. */
  processState: ProcessState;
}

export interface ExtSyscallPayload {
  command: string;
  // Additional fields per command — typed per handler.
  [key: string]: unknown;
}

// ---------------------------------------------------------------------------
// Dispatch table
// ---------------------------------------------------------------------------

// Mutable at module scope so T2+ can register handlers via registerExtSyscall.
const HANDLERS: Record<
  string,
  (payload: ExtSyscallPayload, ctx: ExtSyscallContext) => Promise<number>
> = {};

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/**
 * Dispatch an extended syscall payload to its registered handler.
 *
 * Returns ERRNO_NOTSUP (58) with a console.warn if the command is not
 * registered. "Fail fast, fail clear" — unknown commands are surfaced
 * immediately rather than silently returning 0.
 */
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

/**
 * Register a handler for an extended syscall command.
 *
 * Called by T2+ handler modules at import time. Registering the same name
 * twice overwrites the previous handler (last-write wins; T2+ modules own
 * their command namespaces).
 */
export function registerExtSyscall(
  name: string,
  handler: (payload: ExtSyscallPayload, ctx: ExtSyscallContext) => Promise<number>,
): void {
  HANDLERS[name] = handler;
}
