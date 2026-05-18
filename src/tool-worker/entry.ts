// Phase 3b Tool Worker entry — Task 4 real WASI + JSPI integration.
//
// Receives `Run` messages from ToolPool, instantiates a fresh WASI instance
// per invocation, wraps `_start` via `WebAssembly.promising` so JS can await
// it, and catches WASIProcExit to extract the exit code.
//
// `/tmp` and all MemFS preopens are backed by browser_wasi_shim's in-memory
// Fd table — these work synchronously without JSPI.
//
// `/work` paths use JSPI-wrapped Tauri fs_bridge imports (Slice 4b; see
// wasi-fs-tauri.ts). If JSPI is unavailable the Tauri fs overlay is skipped
// and the shim handles everything (which means /work file I/O will fail with
// ERRNO_BADF since no real file Fd is registered — acceptable because
// BashToolEnv already gates on `degraded` in the happy path).

import { WASI, WASIProcExit, ConsoleStdout, File, OpenFile, Directory, PreopenDirectory } from "@bjorn3/browser_wasi_shim";
import type { ToolRunRequest, ToolWorkerMessage } from "../agent/tool-pool-protocol";
import { buildTauriFsImports, wrapWithSuspending } from "../agent/wasi-fs-tauri";

type SelfWithPostMessage = { postMessage(m: ToolWorkerMessage): void };

// Only wire up the Worker message handler when running inside a Worker
// (typeof self !== "undefined"). Importing this module in Node/vitest for
// unit-testing runModule/handleRun skips this side-effectful assignment.
if (typeof self !== "undefined") {
  self.onmessage = async (ev: MessageEvent) => {
    const msg = ev.data as ToolRunRequest;
    if (msg.type !== "run") return;
    await handleRun(msg);
  };
}

export async function handleRun(msg: ToolRunRequest): Promise<void> {
  const pm = (self as unknown as SelfWithPostMessage).postMessage.bind(self);
  await runModule(msg, pm);
}

/**
 * Core WASI runner — exported for unit-testability.
 *
 * `post` is the postMessage function to use (allows test injection).
 */
export async function runModule(
  msg: ToolRunRequest,
  post: (m: ToolWorkerMessage) => void,
): Promise<void> {
  const stdoutFd = new ConsoleStdout((chunk) => {
    post({ type: "stdout", runId: msg.runId, chunk: chunk.slice() });
  });

  const stderrFd = new ConsoleStdout((chunk) => {
    post({ type: "stderr", runId: msg.runId, chunk: chunk.slice() });
  });

  // fd 0 = stdin (readable File), fd 1 = stdout, fd 2 = stderr.
  // Preopens start at fd 3.
  const stdinFile = new OpenFile(new File(msg.stdin));
  const preopenFds = buildPreopens(msg.preopens);
  const fds = [stdinFile, stdoutFd, stderrFd, ...preopenFds];

  const args = [...msg.args];
  const env = Object.entries(msg.env).map(([k, v]) => `${k}=${v}`);

  const wasi = new WASI(args, env, fds);

  // Build the import object. Start from the shim's sync wasiImport, then
  // overlay JSPI-wrapped Tauri fs imports for /work-backed fds — but only
  // if JSPI is available. If absent, the shim handles everything.
  const jspiAvailable =
    typeof (WebAssembly as Record<string, unknown>)["promising"] === "function" &&
    typeof (WebAssembly as Record<string, unknown>)["Suspending"] === "function";

  let tauriFsAsync: ReturnType<typeof buildTauriFsImports> | null = null;
  let tauriFsOverlay: Record<string, unknown> = {};

  if (jspiAvailable) {
    tauriFsAsync = buildTauriFsImports();
    tauriFsOverlay = wrapWithSuspending(tauriFsAsync);
  }

  const importObject: WebAssembly.Imports = {
    wasi_snapshot_preview1: {
      // Shim's built-in sync impls (proc_exit, environ_get, clock_time_get, …)
      ...(wasi.wasiImport as Record<string, WebAssembly.ImportValue>),
      // JSPI-wrapped Tauri-backed fs impls — only present when JSPI is live.
      // These override the shim's sync handlers for the syscalls they cover.
      // entry.ts comment: for Slice 4b the overlay includes fd_read/fd_write
      // and stubs for the rest. The shim's proc_exit/environ_get/etc. are NOT
      // overridden (they're not in TauriFsImports).
      ...(tauriFsOverlay as Record<string, WebAssembly.ImportValue>),
    },
  };

  let instance: WebAssembly.Instance;
  try {
    instance = await WebAssembly.instantiate(msg.module, importObject);
  } catch (err: unknown) {
    const message = err instanceof Error ? err.message : String(err);
    post({ type: "crashed", runId: msg.runId, error: `instantiate failed: ${message}` });
    return;
  }

  // Wire the instance into the WASI shim so it can access memory.
  wasi.inst = instance as Parameters<typeof wasi.start>[0];

  // Wire memory into the Tauri fs import implementations (if JSPI is live).
  if (tauriFsAsync !== null) {
    const memExport = (instance.exports as Record<string, unknown>)["memory"];
    if (memExport instanceof WebAssembly.Memory) {
      tauriFsAsync.setMemory(memExport);
    }
  }

  // Wrap `_start` with WebAssembly.promising so JS can await suspension.
  const exports = instance.exports as Record<string, unknown>;
  const rawStart = exports["_start"];
  if (typeof rawStart !== "function") {
    post({ type: "crashed", runId: msg.runId, error: "WASM module has no _start export" });
    return;
  }

  const startFn = jspiAvailable
    ? (WebAssembly as unknown as { promising(f: () => void): () => Promise<void> }).promising(
        rawStart as () => void,
      )
    : (rawStart as () => Promise<void>);

  try {
    await startFn();
    post({ type: "done", runId: msg.runId, exitCode: 0 });
  } catch (err: unknown) {
    if (err instanceof WASIProcExit) {
      post({ type: "done", runId: msg.runId, exitCode: err.code });
    } else {
      const message = err instanceof Error ? err.message : String(err);
      post({ type: "crashed", runId: msg.runId, error: message });
    }
  }
}

/**
 * Build the preopen Fd entries from the preopens map.
 * "memfs" preopens get an empty MemFS Directory.
 * "tauri" preopens get an empty Directory stub — actual I/O is intercepted at
 * the syscall level by the JSPI-wrapped Tauri imports in wasi-fs-tauri.ts.
 *
 * TODO(phase-3b/T5): create a real Tauri-backed Fd class for "tauri" preopens
 * that routes path_open/fd_read/fd_write through fs_bridge.
 */
function buildPreopens(
  preopens: Readonly<Record<string, "memfs" | "tauri">>,
): PreopenDirectory[] {
  return Object.entries(preopens).map(
    ([name, _kind]) => new PreopenDirectory(name, new Map()),
  );
}

// Suppress unused-import warnings for Directory (used by PreopenDirectory internally).
void Directory;
