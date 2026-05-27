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

import { WASI, WASIProcExit, ConsoleStdout, File, OpenFile, Directory, PreopenDirectory, Inode } from "@bjorn3/browser_wasi_shim";
import type { ToolRunRequest, ToolWorkerMessage } from "../agent/tool-pool-protocol";
import { buildTauriFsImports, wrapWithSuspending } from "../agent/wasi-fs-tauri";
import { setProcessState, createInitialFdTable } from "../agent/wasi-process-table";
// Side-effect import: registers getcwd, chdir, getpid, isatty, set_env, spawn handlers
// so they are present before wash makes its first path_readlink extended call.
import { registerModuleAccessor, registerSpawnChildWorker, registerInvokeFn } from "../agent/wasi-ext-syscalls-impl";
import { spawnChildWorkerFromToolWorker, toolWorkerInvoke } from "./spawn-proxy";
import { COREUTILS_COMMANDS } from "../agent/coreutils-dispatch";

type SelfWithPostMessage = { postMessage(m: ToolWorkerMessage): void };

// Only wire up the Worker message handler when running inside a Worker
// (typeof self !== "undefined"). Importing this module in Node/vitest for
// unit-testing runModule/handleRun skips this side-effectful assignment.
if (typeof self !== "undefined") {
  // Register the tool-worker-side spawn function so the wasi_ext_spawn handler
  // can ask the main thread to create a fresh child Worker. This must happen
  // before any run message arrives so the first spawn call finds it registered.
  registerSpawnChildWorker(spawnChildWorkerFromToolWorker);

  // Register the tool-worker-side invoke function so flushWorkFileFds (and any
  // other code that needs to call Tauri commands from the tool worker) can
  // post through the main-thread relay. The agent worker registers its own
  // `invoke` from @tauri-apps/api/core, but module state isn't shared across
  // workers — each worker registers what it has access to.
  //
  // toolWorkerInvoke<T>(cmd, args?) matches the InvokeFn contract but its
  // args parameter is narrower (Record<string, unknown>) than Tauri's full
  // InvokeArgs (which also allows number[] | ArrayBuffer | Uint8Array).
  // The tool-worker relay only forwards named-key maps (all real fs_bridge
  // commands use Record args), so we accept the full InvokeArgs type and
  // assert it to Record at the boundary. Non-Record payloads are a misuse of
  // the relay that can't arise in practice.
  const invokeFn: import("../agent/wasi-fs-tauri").InvokeFn = <T>(
    cmd: string,
    args?: import("@tauri-apps/api/core").InvokeArgs,
  ) => toolWorkerInvoke<T>(cmd, args as Record<string, unknown> | undefined);
  registerInvokeFn(invokeFn);

  // Log to logcat so we can diagnose crashes even when the worker dies silently.
  console.log("[tool-worker] module loaded, installing onmessage handler");
  self.onmessage = async (ev: MessageEvent) => {
    const msg = ev.data as ToolRunRequest | { type: "shutdown" };
    // Shutdown message: the parent spawn handler sent this when the requested
    // module was not found. Terminate cleanly to avoid leaking the Worker.
    if (msg.type === "shutdown") {
      console.log("[tool-worker] received shutdown, closing");
      self.close();
      return;
    }
    if (msg.type !== "run") return;
    console.log("[tool-worker] received run message, runId:", msg.runId);
    try {
      await handleRun(msg);
    } catch (err: unknown) {
      // Unhandled rejection from handleRun would crash the worker silently.
      // Catch it here and convert to a crash message so the ToolPool can
      // reject cleanly instead of the worker dying with no explanation.
      const message = err instanceof Error ? err.message : String(err);
      console.error("[tool-worker] unhandled error in handleRun:", message);
      const pm = (self as unknown as { postMessage(m: ToolWorkerMessage): void }).postMessage.bind(self);
      pm({ type: "crashed", runId: msg.runId, error: `unhandled: ${message}` });
    }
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
  // Initialize per-run ProcessState so extended syscalls (path_readlink with
  // "!" prefix) can access cwd, env, pid, and the fd table. The pid is
  // derived from the numeric suffix of runId (e.g. "run-3" → 3); fallback to 0.
  const pid = parseInt(msg.runId.replace(/^run-/, ""), 10) || 0;

  // Build the fd table with stdin/stdout/stderr/preopen fds populated.
  // The postMessage callbacks are wired here so that syscall-level writes
  // (e.g. from T6 fd_write) route to the same sinks as the ConsoleStdout fds.
  const fdTable = createInitialFdTable({
    stdin: msg.stdin.length > 0 ? msg.stdin : undefined,
    stdoutPostMessage: (chunk) => {
      post({ type: "stdout", runId: msg.runId, chunk: chunk.slice() });
    },
    stderrPostMessage: (chunk) => {
      post({ type: "stderr", runId: msg.runId, chunk: chunk.slice() });
    },
  });

  // Rehydrate MemFS from snapshot if the parent sent one (pipe MemFS sharing).
  // This pre-populates /tmp with pipe files written by earlier siblings so the
  // child can read them as stdin. The restore() is a merge — existing entries
  // (e.g. the default /tmp dir) are preserved.
  if (msg.memfsSnapshot !== undefined) {
    fdTable.memfsRoot.restore(msg.memfsSnapshot);
  }

  setProcessState({ pid, cwd: msg.cwd, env: new Map(Object.entries(msg.env)), fdTable });

  // Register the child module accessor for the spawn handler (T5).
  // Uses the childModules map that was passed with this run request (if any).
  const childModulesMap = msg.childModules ?? {};
  registerModuleAccessor((name: string) => childModulesMap[name]);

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

  console.log("[tool-worker] JSPI available:", jspiAvailable, "args:", msg.args);

  let tauriFsAsync: ReturnType<typeof buildTauriFsImports> | null = null;
  let tauriFsOverlay: Record<string, unknown> = {};

  if (jspiAvailable) {
    // Pass toolWorkerInvoke so the Tauri-backed /work fs syscalls can call
    // fs_bridge commands via the main-thread relay (T7).
    // Same adapter as the registerInvokeFn call above — accepts the full
    // InvokeArgs type required by InvokeFn, narrows to Record at the boundary.
    const tauriInvokeFn: import("../agent/wasi-fs-tauri").InvokeFn = <T>(
      cmd: string,
      args?: import("@tauri-apps/api/core").InvokeArgs,
    ) => toolWorkerInvoke<T>(cmd, args as Record<string, unknown> | undefined);
    tauriFsAsync = buildTauriFsImports(tauriInvokeFn, msg.preopens);
    try {
      tauriFsOverlay = wrapWithSuspending(tauriFsAsync);
    } catch (err: unknown) {
      // wrapWithSuspending can throw if WebAssembly.Suspending construction
      // fails at runtime (e.g. function signature mismatch). Fall back to
      // shim-only mode rather than crashing the worker.
      const message = err instanceof Error ? err.message : String(err);
      console.warn("[tool-worker] wrapWithSuspending failed, falling back to shim-only:", message);
      tauriFsOverlay = {};
    }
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

  console.log("[tool-worker] instantiating WASM module...");
  let instance: WebAssembly.Instance;
  try {
    instance = await WebAssembly.instantiate(msg.module, importObject);
  } catch (err: unknown) {
    const message = err instanceof Error ? err.message : String(err);
    console.error("[tool-worker] instantiate failed:", message);
    post({ type: "crashed", runId: msg.runId, error: `instantiate failed: ${message}` });
    return;
  }
  console.log("[tool-worker] WASM instantiated OK");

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

  let startFn: () => Promise<void>;
  if (jspiAvailable) {
    try {
      startFn = (WebAssembly as unknown as { promising(f: () => void): () => Promise<void> }).promising(
        rawStart as () => void,
      );
      console.log("[tool-worker] WebAssembly.promising applied to _start");
    } catch (err: unknown) {
      const message = err instanceof Error ? err.message : String(err);
      console.warn("[tool-worker] WebAssembly.promising failed, falling back to direct call:", message);
      startFn = rawStart as () => Promise<void>;
    }
  } else {
    startFn = rawStart as () => Promise<void>;
  }

  console.log("[tool-worker] calling _start...");
  try {
    await startFn();
    console.log("[tool-worker] _start returned (exit 0)");
    // Serialize child's MemFS and return it as a diff so the parent can merge
    // any /tmp files written during this invocation (e.g. pipe producer files).
    const memfsDiff = fdTable.memfsRoot.serialize();
    post({ type: "done", runId: msg.runId, exitCode: 0, memfsDiff });
  } catch (err: unknown) {
    if (err instanceof WASIProcExit) {
      console.log("[tool-worker] WASIProcExit code:", err.code);
      const memfsDiff = fdTable.memfsRoot.serialize();
      post({ type: "done", runId: msg.runId, exitCode: err.code, memfsDiff });
    } else {
      const message = err instanceof Error ? err.message : String(err);
      console.error("[tool-worker] _start threw:", message);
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
 * A virtual "/" root preopen is always prepended as the first entry. This lets
 * wash locate executables via the shim's synchronous path_open (e.g.
 * path_open(fd_root, "usr/bin/echo")) before calling wasi_ext_spawn. Each
 * coreutils command appears as an empty File under usr/bin/<cmd> and bin/<cmd>.
 *
 * TODO(phase-3b/T5): create a real Tauri-backed Fd class for "tauri" preopens
 * that routes path_open/fd_read/fd_write through fs_bridge.
 */
function buildPreopens(
  preopens: Readonly<Record<string, "memfs" | "tauri">>,
): PreopenDirectory[] {
  const userPreopens = Object.entries(preopens).map(
    ([name, _kind]) => new PreopenDirectory(name, new Map()),
  );
  return [buildCoreutilsRootPreopen(), ...userPreopens];
}

/**
 * Build a PreopenDirectory for "/" containing virtual empty File entries for
 * every coreutils command under usr/bin/<cmd> and bin/<cmd>.
 *
 * **DO NOT DELETE THIS FUNCTION** even though it can look like dead code:
 *
 * Wash discovers available binaries by inspecting the **preopen table at
 * startup** — not via path_open. It iterates fd 3+ (the preopens), enumerates
 * their child entries via fd_readdir, and builds its internal $PATH. Without
 * these stubs present at boot, wash's binary discovery fails with
 * `"failed to find a pre-opened file descriptor through which ..."` even
 * though our WIRED_SYSCALLS path_open would happily serve the binary later.
 *
 * The files have zero-length data — their only purpose is to be discovered
 * by wash. When wash subsequently calls path_open / fd_filestat_get on the
 * discovered path, our virtual-binary handler (wasi-fs-tauri.ts) intercepts.
 * The actual command execution happens in the spawn extended syscall handler
 * (wasi-ext-syscalls-impl.ts).
 *
 * A previous "dead code cleanup" deleted this and broke every coreutils
 * dispatch on Android. The Phase 3c review verdict was wrong on this point;
 * the function is load-bearing. See commits 619fbd5 (delete) and 3dd567c
 * (revert) for evidence.
 */
function buildCoreutilsRootPreopen(): PreopenDirectory {
  // Build the leaf File inodes (zero-length stubs). Each coreutils command
  // gets its own File instance to avoid shared inode contention.
  function makeBinEntries(): Map<string, File> {
    const m = new Map<string, File>();
    for (const cmd of COREUTILS_COMMANDS) {
      m.set(cmd, new File(new Uint8Array(0)));
    }
    return m;
  }

  // bin/ directory: /bin/<cmd>
  const binDir = new Directory(makeBinEntries() as Map<string, Inode>);
  // usr/bin/ directory: /usr/bin/<cmd>
  const usrBinDir = new Directory(makeBinEntries() as Map<string, Inode>);
  const usrDir = new Directory(new Map<string, Inode>([["bin", usrBinDir]]));

  const rootContents = new Map<string, Inode>([
    ["bin", binDir],
    ["usr", usrDir],
  ]);

  return new PreopenDirectory("/", rootContents);
}
