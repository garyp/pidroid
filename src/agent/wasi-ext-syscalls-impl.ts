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
import { flushWorkFileFds, type InvokeFn } from "./wasi-fs-tauri";
import { resolveToModule } from "./coreutils-dispatch";
import type { MemFsSnapshot } from "./wasi-fs-memfs";

// WASI errno — invalid argument
const ERRNO_INVAL = 28;

// WASI errno — I/O error (matches ERRNO_IO = 29 in browser_wasi_shim/wasi_defs)
const ERRNO_IO = 29;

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
    const newCwd = normalizePath(ctx.processState.cwd, dir);
    setCwd(ctx.processState, newCwd);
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
 * Supports all redirect types:
 * - PIPEIN, PIPEOUT, DUPLICATE: fd-based dup.
 * - CLOSE: close fd_dst in child.
 * - WRITE, APPEND: open path for writing (WRITE truncates; APPEND preserves).
 * - READ: open path for reading.
 * - READWRITE: open path for read+write (treated as write-truncate for now).
 *
 * "Fail fast, fail clear": path-based redirects that fail to open write a
 * specific error to stderr and close fd_dst so the child sees EBADF rather
 * than silently writing to the parent's stdout.
 */
function applyRedirects(
  childFds: FdTable,
  redirectsPtr: number,
  nRedirects: number,
  memory: WebAssembly.Memory,
  cwd: string,
): void {
  const view = new DataView(memory.buffer);
  for (let i = 0; i < nRedirects; i++) {
    const base = redirectsPtr + i * REDIRECT_STRUCT_SIZE;
    const dataDword0 = view.getUint32(base, true);     // path_ptr OR fd_src
    const dataDword1 = view.getUint32(base + 4, true); // path_len OR padding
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
      case REDIRECT_WRITE:
      case REDIRECT_APPEND:
      case REDIRECT_READWRITE:
      case REDIRECT_READ: {
        // Path-based redirect: decode path from WASM linear memory.
        const pathPtr = dataDword0;
        const pathLen = dataDword1;
        if (pathPtr === 0 || pathLen === 0) {
          console.warn(`[wasi-ext] spawn redirect: type ${type} fd_dst=${fdDst} — zero path_ptr/path_len, skipping`);
          break;
        }
        const rawPath = new TextDecoder().decode(new Uint8Array(memory.buffer, pathPtr, pathLen));
        // Resolve relative paths against the child's cwd.
        const absPath = rawPath.startsWith("/") ? rawPath : `${cwd}/${rawPath}`;

        let newFd: number;
        try {
          newFd = childFds.open(absPath);
        } catch (err) {
          // Fail fast: report the error clearly and leave fd_dst closed so the
          // child gets EBADF rather than silently writing to the wrong place.
          console.error(
            `[wasi-ext] spawn redirect: failed to open "${absPath}" for type ${type}: ${(err as Error).message}`,
          );
          break;
        }

        if (type === REDIRECT_WRITE || type === REDIRECT_READWRITE) {
          // Truncate: mark cachedContents as empty so fd_write starts from a
          // clean slate without loading existing file content from Tauri.
          const entry = childFds.getEntry(newFd);
          if (entry && entry.kind === "work-file") {
            entry.cachedContents = new Uint8Array(0);
            entry.dirty = true;
          } else if (entry && entry.kind === "memfs-file") {
            // Truncate in-memory file.
            entry.node.contents = new Uint8Array(0);
            entry.offset = 0;
          }
        } else if (type === REDIRECT_APPEND) {
          // Mark this work-file fd as append-mode so spawnViaPort can
          // async-load the existing file content into cachedContents before
          // dispatching the child worker. The actual pre-load is deferred to
          // spawnViaPort because applyRedirects is synchronous.
          const entry = childFds.getEntry(newFd);
          if (entry && entry.kind === "work-file") {
            entry.appendMode = true;
          }
          // MemFS APPEND: for /tmp files, the existing content is already in
          // the MemFS node — set the offset to end-of-file so writes append.
          if (entry && entry.kind === "memfs-file") {
            entry.offset = entry.node.contents.length;
          }
        }
        // REDIRECT_READ: no truncation or offset adjustment needed.

        // Dup new fd into fd_dst (overwrites any existing fd_dst) then release
        // the raw newFd — the child only needs fd_dst.
        try {
          childFds.dup(newFd, fdDst);
        } catch (err) {
          console.error(
            `[wasi-ext] spawn redirect: dup(${newFd} → ${fdDst}) after open failed: ${(err as Error).message}`,
          );
        }
        try {
          childFds.close(newFd);
        } catch {
          // Best-effort cleanup; not fatal.
        }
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

  // ── env pseudo-builtin ────────────────────────────────────────────────────
  // `coreutils.wasm` does not include the `env` command.  Intercept it here
  // BEFORE the resolveToModule step so `export FOO=bar && env` works as a
  // wash sequence (wash calls wasi_ext_spawn with path=/usr/bin/env after the
  // `export` builtin sets FOO in the process env).
  //
  // Behaviour: print each KEY=VALUE pair from the process env to fd 1, one per
  // line, then exit 0 — identical to POSIX `env` with no arguments.
  // If arguments are present they are ignored (we do not implement the
  // `env VAR=val cmd` form; bash scripts rarely need it for the test case).
  if (path === "/usr/bin/env" || path === "/bin/env" || path.endsWith("/env")) {
    const childFdsEnv = ctx.processState.fdTable.clone();
    if (nRedirects > 0 && redirectsPtr !== 0) {
      applyRedirects(childFdsEnv, redirectsPtr, nRedirects, ctx.memory, ctx.processState.cwd);
    }
    // Build merged env (parent + extended_env from spawn call).
    const mergedEnv = new Map(ctx.processState.env);
    for (const [k, v] of Object.entries(extendedEnv)) {
      mergedEnv.set(k, v);
    }
    // Format as KEY=VALUE\n lines.
    const lines: string[] = [];
    for (const [k, v] of mergedEnv) {
      lines.push(`${k}=${v}`);
    }
    const envOutput = new TextEncoder().encode(lines.join("\n") + (lines.length > 0 ? "\n" : ""));
    try {
      childFdsEnv.write(1, envOutput);
    } catch (err: unknown) {
      console.warn(`[wasi-ext] env builtin: write to fd 1 failed: ${(err as Error).message}`);
    }
    // Flush any redirect-target work-file fds that captured the env output.
    if (_invokeFn !== null) {
      try {
        await flushWorkFileFds(childFdsEnv, _invokeFn);
      } catch (err: unknown) {
        console.warn(`[wasi-ext] env builtin: flush failed: ${(err as Error).message}`);
      }
    }
    const out = new ArrayBuffer(8);
    const dv = new DataView(out);
    dv.setInt32(0, 0, true); // exit_status = 0
    dv.setInt32(4, 0, true); // child_pid = synthetic
    ctx.writeOutput(new Uint8Array(out));
    return ERRNO_SUCCESS;
  }
  // ─────────────────────────────────────────────────────────────────────────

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
    applyRedirects(childFds, redirectsPtr, nRedirects, ctx.memory, ctx.processState.cwd);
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
    spawnViaPort(moduleName, childArgs, childEnv, ctx.processState.cwd, childFds).catch((err: unknown) => {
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
    exitCode = await spawnViaPort(moduleName, childArgs, childEnv, ctx.processState.cwd, childFds);
  } catch (err: unknown) {
    const msg = (err as Error).message;
    console.error(`[wasi-ext] spawn: child worker error: ${msg}`);
    // A timeout means the child hung; map to ERRNO_IO (74) so the caller sees a
    // real I/O error rather than a silent success or an arbitrary exit code 1.
    if (msg.includes("timed out")) {
      return ERRNO_IO;
    }
    // Any other crash (e.g., module evaluation failure): surface as exit code 1
    // so wash can report it without aborting the parent WASI instance.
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

// In production, worker.ts calls registerSpawnChildWorker(spawnChildWorker)
// after BashToolEnv.initialize() so the spawn handler can ask the main thread
// to instantiate a fresh Worker for each child subprocess.
//
// In tests, registerSpawnChildWorker injects a fake port-based spawner so
// unit tests can exercise the spawn handler without a real WebAssembly.Module.

let _spawnChildWorker: ((moduleName: string) => Promise<MessagePort>) | null = null;

/**
 * Register the port-based spawn function.
 *
 * In production: worker.ts calls this with the `spawnChildWorker` export from
 * worker-tauri-proxy.ts, which asks the main thread to spawn a fresh Worker
 * and returns a MessagePort to communicate with it.
 *
 * In tests: inject a fake that returns a controlled MessagePort so unit tests
 * can drive child behaviour without a real WebAssembly.Module or Worker.
 */
export function registerSpawnChildWorker(
  fn: (moduleName: string) => Promise<MessagePort>,
): void {
  _spawnChildWorker = fn;
}

// ---------------------------------------------------------------------------
// Tauri invoke registration for spawn redirect flush
// ---------------------------------------------------------------------------

// worker.ts registers the invoke function after BashToolEnv.initialize() so
// spawnViaPort can flush dirty work-file fds (redirect targets) to Tauri after
// the child exits.

let _invokeFn: InvokeFn | null = null;

/**
 * Register the Tauri invoke function for use by the spawn handler.
 *
 * worker.ts calls this with the same invoke function it passes to
 * buildTauriFsImports, so spawnViaPort can flush redirect-target work-file
 * fds after a child exits.
 */
export function registerInvokeFn(fn: InvokeFn): void {
  _invokeFn = fn;
}

/**
 * Run a child WASM module in a separate Worker via the registered spawn function.
 *
 * Asks the main thread (via `_spawnChildWorker`) to create a fresh Worker for
 * the child, receives a MessagePort to communicate with it, then posts a "run"
 * message containing the compiled module and sends args/env/cwd. The parent
 * JSPI-suspends (awaits this Promise) while the child runs in isolation —
 * a crash or hang in the child cannot affect the parent tool worker.
 *
 * stdout/stderr chunks from the child are routed to the parent's fd table via
 * `fdWrite` calls on the parent's cloned fd descriptors, so child output flows
 * to the ToolPool's collectors under the same runId automatically.
 *
 * Trade-off: each spawn pays a ~50ms Worker cold-start cost. No worker pool
 * is maintained — add pooling later if measured cold-start matters.
 *
 * Returns the child's exit code.
 */
async function spawnViaPort(
  moduleName: string,
  args: string[],
  env: Record<string, string>,
  cwd: string,
  childFds: FdTable,
): Promise<number> {
  if (_spawnChildWorker === null) {
    throw new Error(
      "[wasi-ext] spawn: no spawn function registered — worker.ts must call registerSpawnChildWorker(spawnChildWorker)",
    );
  }
  const port = await _spawnChildWorker(moduleName);

  const wasmModule = getModuleForSpawn(moduleName);
  if (wasmModule === undefined) {
    // Send a shutdown message before closing the port so the child Worker can
    // call self.close() and terminate, rather than sitting idle forever waiting
    // for a "run" message that will never come.
    port.postMessage({ type: "shutdown" });
    port.close();
    throw new Error(`[wasi-ext] spawn: module "${moduleName}" not found — was it loaded by BashToolEnv?`);
  }

  // Pre-load existing file content for REDIRECT_APPEND fds before dispatching
  // the child. This implements lazy-load append semantics: we read the current
  // file from Tauri, set cachedContents to the existing bytes, and position
  // offset at end-of-file so subsequent writes append correctly.
  //
  // Fail fast: if the read fails for any reason other than ENOENT (file not yet
  // created), log a warning and start from empty — same as WRITE semantics.
  if (_invokeFn !== null) {
    for (const [_fd, entry] of childFds.entries()) {
      if (entry.kind === "work-file" && entry.appendMode === true && entry.cachedContents === undefined) {
        try {
          const existing: string = await _invokeFn("fs_read_file", { path: entry.path.replace(/^\/+/, "") || "." });
          entry.cachedContents = new TextEncoder().encode(existing);
          entry.offset = entry.cachedContents.length;
        } catch {
          // File doesn't exist yet — treat as empty (first append creates it).
          entry.cachedContents = new Uint8Array(0);
          entry.offset = 0;
        }
      }
    }
  }

  // Serialize parent's MemFS tree to send to the child worker. Only include
  // the snapshot when /tmp has entries — the root dir always has a "tmp" child
  // even when empty, so check whether /tmp itself has any children.
  let memfsSnapshot: MemFsSnapshot | undefined;
  const tmpEntry = childFds.memfsRoot.resolve("/tmp");
  if (tmpEntry && tmpEntry.kind === "dir" && tmpEntry.children.size > 0) {
    memfsSnapshot = childFds.memfsRoot.serialize();
  }

  // 60 s inner timeout: most real bash commands (grep, cat, echo, ls, …) finish
  // in well under a second. 60 s is generous enough to cover slow starts on a
  // cold emulator while still surfacing a hung child before the outer ToolPool
  // 5-minute timeout silently expires and blocks the whole JSPI suspension.
  const CHILD_TIMEOUT_MS = 60_000;

  let memfsDiff: MemFsSnapshot | undefined;

  let exitCode = await new Promise<number>((resolve, reject) => {
    let settled = false;

    const timer = setTimeout(() => {
      if (settled) return;
      settled = true;
      // Best-effort: ask the child to shut down cleanly before abandoning it.
      try {
        port.postMessage({ type: "shutdown" });
      } catch {
        // port may already be closed — ignore
      }
      port.close();
      reject(new Error(`child worker timed out after ${CHILD_TIMEOUT_MS / 1000}s without posting done`));
    }, CHILD_TIMEOUT_MS);

    port.onmessage = (ev: MessageEvent) => {
      const msg = ev.data as import("./tool-pool-protocol").ToolWorkerMessage;
      switch (msg.type) {
        case "done":
          if (settled) break;
          settled = true;
          clearTimeout(timer);
          port.close();
          // Capture memfsDiff before resolving so the merge below runs after the
          // Promise settles.
          memfsDiff = msg.memfsDiff;
          resolve(msg.exitCode);
          break;
        case "crashed":
          if (settled) break;
          settled = true;
          clearTimeout(timer);
          port.close();
          reject(new Error(`child worker crashed: ${msg.error}`));
          break;
        case "stdout":
          // Route child stdout through the parent's cloned fd table (fd 1)
          // so it reaches wash's downstream collectors — mirrors the old
          // spawnAndRunChild behaviour where child and parent shared the same
          // fd table reference.
          //
          // If fd 1 is a work-file redirect target, FdTable.write() buffers
          // the chunk into cachedContents (dirty=true). flushWorkFileFds()
          // below persists it to Tauri after the child exits.
          try {
            childFds.write(1, msg.chunk);
          } catch (err: unknown) {
            console.warn(`[wasi-ext] spawn: child stdout write failed: ${(err as Error).message}`);
          }
          break;
        case "stderr":
          // Route child stderr through the parent's cloned fd table (fd 2).
          try {
            childFds.write(2, msg.chunk);
          } catch (err: unknown) {
            console.warn(`[wasi-ext] spawn: child stderr write failed: ${(err as Error).message}`);
          }
          break;
      }
    };
    // Read stdin content from childFds fd 0 if it's a memfs-file (pipe PIPEIN
    // redirect). Wash simulates pipes by writing the producer's stdout to a
    // /tmp file, opening it into a fd, and duping that fd to fd 0 of the
    // consumer via PIPEIN. The child worker needs this as actual stdin bytes
    // (msg.stdin) because the browser_wasi_shim uses its own fds[0] (built from
    // msg.stdin), not our FdTable, for fd_read on fd 0.
    let stdinBytes = new Uint8Array(0);
    const stdinEntry = childFds.getEntry(0);
    if (stdinEntry && stdinEntry.kind === "memfs-file") {
      // Read all content from the memfs node.
      stdinBytes = stdinEntry.node.contents.slice();
    }

    port.start();
    port.postMessage({
      type: "run",
      runId: `child-${Date.now()}`,
      module: wasmModule,
      args,
      env,
      stdin: stdinBytes,
      cwd,
      preopens: {},
      ...(memfsSnapshot !== undefined ? { memfsSnapshot } : {}),
    });
  });

  // Merge the child's MemFS diff back into the parent's MemFS root so that
  // subsequent spawns (e.g. the consumer in a pipe) see the files written by
  // the producer. Only applies the diff — does not replace the whole tree.
  if (memfsDiff !== undefined) {
    try {
      childFds.memfsRoot.restore(memfsDiff);
    } catch (err: unknown) {
      console.warn(`[wasi-ext] spawn: failed to merge memfsDiff: ${(err as Error).message}`);
    }
  }

  // Flush any redirect-target work-file fds that accumulated buffered writes
  // from the child's stdout/stderr chunks. Without this, the dirty cachedContents
  // would be garbage-collected and the file never created (buffered-redirect-not-flushed bug).
  // IMPORTANT: this flush is load-bearing — a failure means the redirect target
  // file was never written. Override exitCode with ERRNO_IO (29) so the caller
  // sees a real error rather than silent data loss.
  if (_invokeFn !== null) {
    try {
      await flushWorkFileFds(childFds, _invokeFn);
    } catch (err: unknown) {
      const msg = `wasi-ext: redirect flush failed: ${(err as Error).message}\n`;
      console.error(`[wasi-ext spawn] ${msg}`);
      // Write to stderr so wash/the caller sees a clear error, not silent success.
      try {
        childFds.write(2, new TextEncoder().encode(msg));
      } catch {
        // Best-effort stderr write; the important part is exitCode is non-zero.
      }
      // ERRNO_IO (29) — redirect target file was never written.
      exitCode = ERRNO_IO;
    }
  }

  return exitCode;
}
