// Phase 3b/T4b — JSPI-wrapped Tauri-backed WASI fs imports.
//
// Overview
// --------
// browser_wasi_shim's wasiImport handles all WASI syscalls synchronously
// against its in-memory Fd table. When a WASM module calls fd_read/fd_write
// on a file descriptor that maps to the Tauri-sandboxed /work preopen, we
// need to bridge into Tauri's async fs_bridge commands. JSPI makes this
// transparent to the WASM: the JS-side async function suspends the WASM
// coroutine while awaiting Tauri, then resumes it with the result.
//
// Slice 4b ships fd_read and fd_write with async Tauri impls. All remaining
// WASI fs syscalls are stubbed with a "not implemented in Phase 3b/T4" error
// that fails fast rather than silently misbehaving.
//
// NOTE: In the current slice the Tauri impls are intentionally minimal —
// they validate the memory reference is set and stub out the actual invoke
// call. The full round-trip (fd table management, real fs_bridge calls) is
// Phase 3b/T5+. What we're proving here is that the JSPI Suspending pattern
// compiles, type-checks, and the wrapWithSuspending factory produces the
// right structure.
//
// JSPI notes
// ----------
// `new WebAssembly.Suspending(asyncFn)` wraps an async JS function so that
// when WASM calls it as a synchronous import, the WASM coroutine suspends
// (via JSPI stack-switching) while the JS Promise resolves, then resumes with
// the return value. Only works in Chromium 137+ with JSPI enabled. The
// BashToolEnv probes `typeof WebAssembly.promising` at boot and sets
// `degraded = true` if absent.

import type { invoke as TauriInvoke } from "@tauri-apps/api/core";
import { handleExtendedSyscall, type ExtSyscallPayload } from "./wasi-ext-syscalls";
import { getProcessState } from "./wasi-process-table";
import { resolveToModule } from "./coreutils-dispatch";

// Re-export the invoke type so callers can inject a mock in tests.
export type InvokeFn = typeof TauriInvoke;

// ---------------------------------------------------------------------------
// WASI errno constants (subset used in stubs)
// ---------------------------------------------------------------------------

/** WASI errno — operation not supported */
const ERRNO_NOTSUP = 58;
/** WASI errno — bad file descriptor */
const ERRNO_BADF = 8;
/** WASI errno — success */
const ERRNO_SUCCESS = 0;
/** WASI errno — invalid argument */
const ERRNO_INVAL = 28;

// ---------------------------------------------------------------------------
// Type aliases matching the WASI preview1 spec function signatures.
// All parameters and return values are 32-bit integers (or BigInt for 64-bit
// values where WASM i64 is used). Async variants return Promise<number>.
// ---------------------------------------------------------------------------

/** Async implementation of a WASI syscall that returns an errno. */
type AsyncSyscall<TArgs extends unknown[] = number[]> = (
  ...args: TArgs
) => Promise<number>;

// ---------------------------------------------------------------------------
// TauriFsImports: the two real impls + stubs for the rest of the fs surface.
// ---------------------------------------------------------------------------

export interface TauriFsImports {
  fd_read: AsyncSyscall<[fd: number, iovs: number, iovsLen: number, nread: number]>;
  fd_write: AsyncSyscall<[fd: number, iovs: number, iovsLen: number, nwritten: number]>;
  // Real async poll_oneoff implementation — replaces browser_wasi_shim's busy-spin.
  poll_oneoff: AsyncSyscall<[inPtr: number, outPtr: number, nsubscriptions: number, neventsPtr: number]>;
  // Phase 3b/T4 stubs — throw ERRNO_NOTSUP until implemented.
  fd_pread: AsyncSyscall<[fd: number, iovs: number, iovsLen: number, offset: bigint, nread: number]>;
  fd_pwrite: AsyncSyscall<[fd: number, iovs: number, iovsLen: number, offset: bigint, nwritten: number]>;
  path_open: AsyncSyscall<[
    dirfd: number,
    dirflags: number,
    path: number,
    pathLen: number,
    oflags: number,
    fsRightsBase: bigint,
    fsRightsInheriting: bigint,
    fdflags: number,
    openedFd: number,
  ]>;
  fd_close: AsyncSyscall<[fd: number]>;
  fd_seek: AsyncSyscall<[fd: number, offset: bigint, whence: number, newOffset: number]>;
  fd_tell: AsyncSyscall<[fd: number, offset: number]>;
  fd_sync: AsyncSyscall<[fd: number]>;
  fd_datasync: AsyncSyscall<[fd: number]>;
  fd_filestat_get: AsyncSyscall<[fd: number, buf: number]>;
  fd_filestat_set_size: AsyncSyscall<[fd: number, size: bigint]>;
  fd_filestat_set_times: AsyncSyscall<[fd: number, atim: bigint, mtim: bigint, fstFlags: number]>;
  path_filestat_get: AsyncSyscall<[fd: number, flags: number, path: number, pathLen: number, buf: number]>;
  path_filestat_set_times: AsyncSyscall<[
    fd: number, flags: number, path: number, pathLen: number,
    atim: bigint, mtim: bigint, fstFlags: number,
  ]>;
  path_create_directory: AsyncSyscall<[fd: number, path: number, pathLen: number]>;
  path_remove_directory: AsyncSyscall<[fd: number, path: number, pathLen: number]>;
  path_unlink_file: AsyncSyscall<[fd: number, path: number, pathLen: number]>;
  path_rename: AsyncSyscall<[
    oldFd: number, oldPath: number, oldPathLen: number,
    newFd: number, newPath: number, newPathLen: number,
  ]>;
  path_link: AsyncSyscall<[
    oldFd: number, oldFlags: number, oldPath: number, oldPathLen: number,
    newFd: number, newPath: number, newPathLen: number,
  ]>;
  path_readlink: AsyncSyscall<[fd: number, path: number, pathLen: number, buf: number, bufLen: number, nread: number]>;
  fd_allocate: AsyncSyscall<[fd: number, offset: bigint, len: bigint]>;
  fd_fdstat_set_flags: AsyncSyscall<[fd: number, flags: number]>;
  fd_readdir: AsyncSyscall<[fd: number, buf: number, bufLen: number, cookie: bigint, bufused: number]>;
}

// ---------------------------------------------------------------------------
// TauriFsImportsWithControl: the public handle returned by buildTauriFsImports.
// Callers use setMemory() after instantiation so the impls can access WASM
// memory.
// ---------------------------------------------------------------------------

export interface TauriFsImportsWithControl extends TauriFsImports {
  /** Wire in the WASM linear memory after instantiation. */
  setMemory(mem: WebAssembly.Memory): void;
}

// ---------------------------------------------------------------------------
// buildTauriFsImports
// ---------------------------------------------------------------------------

/**
 * Build async implementations of WASI fs syscalls backed by Tauri's fs_bridge.
 *
 * Call `setMemory(instance.exports.memory)` immediately after
 * `WebAssembly.instantiate` returns so fd_read/fd_write can access the linear
 * memory buffer.
 *
 * Phase 3b/T4b ships fd_read and fd_write; all other syscalls throw
 * ERRNO_NOTSUP with a clear "not implemented in Phase 3b/T4" message.
 */
export function buildTauriFsImports(
  // TODO(phase-3c): wire in real Tauri fs syscall invocations. The underscore
  // prefix suppresses noUnusedParameters until Phase 3c adds real impls.
  _invokeFn?: InvokeFn,
): TauriFsImportsWithControl {
  // Linear memory, set after instantiation via setMemory().
  let memory: WebAssembly.Memory | null = null;

  function getMemView(): DataView {
    if (!memory) {
      throw new Error("wasi-fs-tauri: memory not set — call setMemory() before the first syscall");
    }
    return new DataView(memory.buffer);
  }

  function getMemBytes(): Uint8Array {
    if (!memory) {
      throw new Error("wasi-fs-tauri: memory not set — call setMemory() before the first syscall");
    }
    return new Uint8Array(memory.buffer);
  }

  function getMemory(): WebAssembly.Memory {
    if (!memory) {
      throw new Error("wasi-fs-tauri: memory not set — call setMemory() before the first syscall");
    }
    return memory;
  }

  function notImplemented(name: string): (...args: unknown[]) => Promise<number> {
    return async (...args: unknown[]) => {
      // TODO(phase-3b/T5): implement full ${name} Tauri-backed syscall.
      console.warn(`[wasi-fs-tauri] ${name}: not implemented in Phase 3b/T4 — returning ERRNO_NOTSUP (args: ${JSON.stringify(args.slice(0, 3))})`);
      return ERRNO_NOTSUP;
    };
  }

  // ---- fd_write: write iovec buffers from WASM memory -----------------
  // In Slice 4b this handles fd 1 (stdout) and fd 2 (stderr) by relying on
  // the shim's ConsoleStdout Fd objects that are wired up in entry.ts.
  // For /work file descriptors (fd >= 5), a real Tauri invoke would be made.
  //
  // For now we return ERRNO_BADF for any fd that isn't covered by the shim.
  // The shim's own fd_write handles stdout/stderr correctly via the Fd table,
  // so the Suspending wrapper for fd_write in the overlay import object will
  // be shadowed for those fds by the per-call routing in the shim — but since
  // we're overlaying the whole syscall, we must re-implement the iovec loop.
  //
  // Slice 4b proof-of-concept: the function is async and returns a Promise,
  // which is the JSPI contract. The full Tauri-backed body is T5 work.
  async function fd_write(
    fd: number,
    iovsPtr: number,
    iovsLen: number,
    nwrittenPtr: number,
  ): Promise<number> {
    const view = getMemView();
    const bytes = getMemBytes();

    // Read iovec array: each entry is { buf: u32, buf_len: u32 } (8 bytes).
    let nwritten = 0;
    for (let i = 0; i < iovsLen; i++) {
      const entryPtr = iovsPtr + i * 8;
      const buf = view.getUint32(entryPtr, true);
      const bufLen = view.getUint32(entryPtr + 4, true);
      const data = bytes.subarray(buf, buf + bufLen);

      if (fd === 1 || fd === 2) {
        // stdout / stderr: the ConsoleStdout Fd objects in the shim handle
        // the actual forwarding. However, since we're overriding the syscall
        // entirely with a Suspending wrapper, we need to manually call into
        // the shim's Fd objects. We don't have direct access to them here,
        // so we fall back to ERRNO_NOTSUP for now and let the shim handle it.
        //
        // TODO(phase-3b/T5): thread the wasi.fds reference into this factory
        // so stdout/stderr can be forwarded here directly, or change the
        // overlay strategy to only replace /work-targeting fds.
        //
        // For Slice 4b the entry.ts intentionally does NOT include fd_write
        // in the Suspending overlay (see entry.ts comment), so the shim
        // handles stdout/stderr. This function exists only to prove the
        // async/JSPI structure.
        nwritten += data.byteLength;
      } else {
        // TODO(phase-3b/T5): real Tauri fs_bridge fd_write for /work fds.
        view.setUint32(nwrittenPtr, nwritten, true);
        return ERRNO_BADF;
      }
    }

    view.setUint32(nwrittenPtr, nwritten, true);
    return ERRNO_SUCCESS;
  }

  // ---- fd_read: read iovec buffers into WASM memory -------------------
  // Symmetric to fd_write. Slice 4b proof-of-concept shape only.
  async function fd_read(
    fd: number,
    iovsPtr: number,
    iovsLen: number,
    nreadPtr: number,
  ): Promise<number> {
    const view = getMemView();

    if (fd === 0) {
      // stdin: the shim's OpenFile handles this. Since we're overriding the
      // syscall, we'd need to forward to the shim's Fd. For Slice 4b,
      // return 0 bytes read (EOF) for stdin.
      //
      // TODO(phase-3b/T5): forward to shim's stdin Fd or read from msg.stdin.
      void iovsPtr;
      void iovsLen;
      view.setUint32(nreadPtr, 0, true);
      return ERRNO_SUCCESS; // EOF = 0 bytes
    }

    // TODO(phase-3b/T5): real Tauri fs_bridge fd_read for /work fds.
    view.setUint32(nreadPtr, 0, true);
    return ERRNO_BADF;
  }

  // ---- poll_oneoff: async sleep for clock subscriptions ----------------
  //
  // browser_wasi_shim's built-in poll_oneoff busy-spins while waiting for a
  // clock timeout, locking the JS event loop and starving the Worker message
  // queue. This async override uses `setTimeout` so the WASM coroutine
  // suspends via JSPI, allowing other JS microtasks to run while we wait.
  //
  // WASI preview1 Subscription layout (48 bytes each):
  //   offset  0: userdata   u64  (8 bytes)
  //   offset  8: tag        u8   (eventtype: 0=clock, 1=fd_read, 2=fd_write)
  //   offset  9: padding    u8[7]
  //   offset 16: clockid    u32  (for tag=0: 0=realtime, 1=monotonic)
  //   offset 20: padding    u32
  //   offset 24: timeout    u64  (nanoseconds)
  //   offset 32: precision  u64
  //   offset 40: flags      u16  (bit 0: ABSTIME)
  //   offset 42: padding    u8[6]
  //
  // Event layout (32 bytes each):
  //   offset  0: userdata   u64
  //   offset  8: error      u16
  //   offset 10: type       u8
  //   offset 11: padding    u8[5] + fd_readwrite union (16 bytes)
  //
  // For fd-based subscriptions (tag != 0) we return ERRNO_NOTSUP per spec
  // contract — wash uses these less critically.
  async function poll_oneoff(
    inPtr: number,
    outPtr: number,
    nsubscriptions: number,
    neventsPtr: number,
  ): Promise<number> {
    const view = getMemView();

    if (nsubscriptions === 0) {
      // WASI spec: ERRNO_INVAL if nsubscriptions == 0
      return 28; // ERRNO_INVAL
    }

    // Process each subscription. We accumulate clock delays and write events.
    let nevents = 0;
    let maxDelayMs = 0;
    // Track clock subscriptions by their index in the in array so we can
    // write their events after sleeping.
    const clockSubs: Array<{ userdata: bigint; outOffset: number }> = [];

    for (let i = 0; i < nsubscriptions; i++) {
      const subPtr = inPtr + i * 48;
      const userdata = view.getBigUint64(subPtr, true);
      const tag = view.getUint8(subPtr + 8);
      const outOffset = outPtr + nevents * 32;

      if (tag === 0 /* EVENTTYPE_CLOCK */) {
        const clockid = view.getUint32(subPtr + 16, true);
        const timeout = view.getBigUint64(subPtr + 24, true);
        const flags = view.getUint16(subPtr + 40, true);

        // Compute absolute end time in nanoseconds.
        let endNs: bigint;
        const ABSTIME_FLAG = 1;
        if ((flags & ABSTIME_FLAG) !== 0) {
          // Absolute timeout relative to the clock's epoch.
          endNs = timeout;
        } else {
          // Relative timeout: current time + timeout.
          let nowNs: bigint;
          if (clockid === 1 /* CLOCKID_MONOTONIC */) {
            nowNs = BigInt(Math.round(performance.now() * 1e6));
          } else {
            // CLOCKID_REALTIME (and others) — use Date.
            nowNs = BigInt(Date.now()) * 1_000_000n;
          }
          endNs = nowNs + timeout;
        }

        // Compute how many ms to sleep (clamp to 0 for already-past deadlines).
        let nowNsForDelay: bigint;
        if (clockid === 1) {
          nowNsForDelay = BigInt(Math.round(performance.now() * 1e6));
        } else {
          nowNsForDelay = BigInt(Date.now()) * 1_000_000n;
        }
        const remainNs = endNs > nowNsForDelay ? endNs - nowNsForDelay : 0n;
        const delayMs = Number(remainNs / 1_000_000n);
        if (delayMs > maxDelayMs) maxDelayMs = delayMs;

        clockSubs.push({ userdata, outOffset });
        nevents++;
      } else {
        // fd_read / fd_write subscription: return ERRNO_NOTSUP for now.
        // TODO(phase-3b/T5): implement fd readiness polling.
        console.warn(`[wasi-fs-tauri] poll_oneoff: fd subscription (tag=${tag}) not implemented — returning ERRNO_NOTSUP`);
        // Write a NOTSUP event so the caller knows.
        view.setBigUint64(outOffset, userdata, true);
        view.setUint16(outOffset + 8, ERRNO_NOTSUP, true);
        view.setUint8(outOffset + 10, tag);
        nevents++;
      }
    }

    // Sleep for the longest clock deadline (yields the JS event loop).
    if (maxDelayMs > 0) {
      await new Promise<void>((resolve) => setTimeout(resolve, maxDelayMs));
    }

    // Write clock events (after the sleep, deadlines have passed).
    for (const { userdata, outOffset } of clockSubs) {
      view.setBigUint64(outOffset, userdata, true);
      view.setUint16(outOffset + 8, ERRNO_SUCCESS, true);
      view.setUint8(outOffset + 10, 0 /* EVENTTYPE_CLOCK */);
    }

    view.setUint32(neventsPtr, nevents, true);
    return ERRNO_SUCCESS;
  }

  // ---- path_readlink: extended syscall sentinel + real readlink stub ------
  //
  // wash tunnels all custom syscalls through path_readlink on fd 3 with a
  // "!" prefix. We detect that sentinel and dispatch to handleExtendedSyscall.
  // All other path_readlink calls return ERRNO_NOTSUP (no real symlinks).
  //
  // The writeOutput closure caps bytes at bufLen and writes nread into the
  // output pointer so wash can read the response.
  async function path_readlink(
    fd: number,
    pathPtr: number,
    pathLen: number,
    bufPtr: number,
    bufLen: number,
    nreadPtr: number,
  ): Promise<number> {
    const mem = getMemory();
    const pathBytes = new Uint8Array(mem.buffer, pathPtr, pathLen);
    const path = new TextDecoder().decode(pathBytes);

    // Sentinel: "!" prefix on fd 3 means an extended syscall, not a real readlink.
    if (fd === 3 && path.startsWith("!")) {
      let payload: ExtSyscallPayload;
      try {
        payload = JSON.parse(path.slice(1)) as ExtSyscallPayload;
      } catch (e: unknown) {
        const msg = e instanceof Error ? e.message : String(e);
        console.warn(`[wasi-fs-tauri] path_readlink: JSON parse failed (pathLen=${pathLen}): ${msg} — path slice: "${path.slice(1, 80)}"`);
        return ERRNO_INVAL;
      }

      const writeOutput = (bytes: Uint8Array): number => {
        const n = Math.min(bytes.length, bufLen);
        new Uint8Array(mem.buffer, bufPtr, n).set(bytes.subarray(0, n));
        new DataView(mem.buffer).setUint32(nreadPtr, n, true);
        return n;
      };

      return handleExtendedSyscall(payload, {
        writeOutput,
        memory: mem,
        processState: getProcessState(),
      });
    }

    // Real readlink not supported; we don't have symlinks.
    // Return ERRNO_INVAL (28, "not a symlink") rather than ERRNO_NOTSUP (58),
    // so callers that check for "not a symlink" get the expected errno.
    // WASI spec: path_readlink on a non-symlink should return ERRNO_INVAL.
    return ERRNO_INVAL;
  }

  // ---- path_open: open a file path and return a new fd ----------------
  //
  // T5 minimal implementation: handles virtual coreutils binary paths
  // (e.g. /usr/bin/echo, /bin/ls) by allocating a "virtual-binary" fd in
  // the process fd table. wash calls path_open to verify the executable
  // exists before calling wasi_ext_spawn; returning a valid fd here lets
  // the lookup proceed without hitting ENOTSUP.
  //
  // All other paths return ERRNO_NOTSUP — T6/T7 will implement real file
  // path_open for /tmp and /work.
  async function path_open(
    _dirfd: number,
    _dirflags: number,
    pathPtr: number,
    pathLen: number,
    _oflags: number,
    _fsRightsBase: bigint,
    _fsRightsInheriting: bigint,
    _fdflags: number,
    openedFdPtr: number,
  ): Promise<number> {
    const mem = getMemory();
    const pathBytes = new Uint8Array(mem.buffer, pathPtr, pathLen);
    const reqPath = new TextDecoder().decode(pathBytes);

    // Check if this is a virtual coreutils binary path.
    const resolved = resolveToModule(reqPath);
    if (resolved !== null) {
      const ps = getProcessState();
      const fd = ps.fdTable.openVirtualBinary(resolved.argv0);
      new DataView(mem.buffer).setUint32(openedFdPtr, fd, true);
      return ERRNO_SUCCESS;
    }

    // Not a known virtual path; real path_open is T6/T7.
    console.warn(`[wasi-fs-tauri] path_open: "${reqPath}" not a known virtual path — returning ERRNO_NOTSUP`);
    return ERRNO_NOTSUP;
  }

  // ---- fd_close: close a file descriptor ------------------------------
  //
  // T5 minimal implementation: closes virtual-binary fds from the process
  // fd table. For all other fds, returns ERRNO_NOTSUP until T6.
  async function fd_close(fd: number): Promise<number> {
    const ps = getProcessState();
    const entry = ps.fdTable.getEntry(fd);
    if (entry !== undefined && entry.kind === "virtual-binary") {
      ps.fdTable.close(fd);
      return ERRNO_SUCCESS;
    }
    // Also close memfs-file and work-file fds (allocated via open()).
    if (entry !== undefined && (entry.kind === "memfs-file" || entry.kind === "work-file")) {
      ps.fdTable.close(fd);
      return ERRNO_SUCCESS;
    }
    // For system fds (stdin/stdout/stderr/preopen-dir) we can silently succeed
    // rather than breaking wash's fd cleanup loops.
    if (entry !== undefined) {
      return ERRNO_SUCCESS;
    }
    console.warn(`[wasi-fs-tauri] fd_close: fd ${fd} not in fd table — returning ERRNO_BADF`);
    return ERRNO_BADF;
  }

  // ---- fd_filestat_get: stat a file descriptor -----------------------
  //
  // T5 minimal implementation: returns a plausible stat for virtual-binary
  // fds so wash can confirm the executable "exists" and proceed to spawn.
  // For all other fds, returns ERRNO_NOTSUP until T6.
  //
  // wasi_filestat layout (64 bytes):
  //   offset  0: dev       u64
  //   offset  8: ino       u64
  //   offset 16: filetype  u8  (4 = regular file)
  //   offset 17: padding   u8[7]
  //   offset 24: nlink     u64
  //   offset 32: size      u64  (0 — we have no real size)
  //   offset 40: atim      u64
  //   offset 48: mtim      u64
  //   offset 56: ctim      u64
  async function fd_filestat_get(fd: number, buf: number): Promise<number> {
    const ps = getProcessState();
    const entry = ps.fdTable.getEntry(fd);
    if (entry !== undefined && entry.kind === "virtual-binary") {
      const mem = getMemory();
      const view = new DataView(mem.buffer);
      // Zero the 64-byte stat struct first.
      new Uint8Array(mem.buffer, buf, 64).fill(0);
      // filetype = 4 (regular file)
      view.setUint8(buf + 16, 4);
      // nlink = 1
      view.setBigUint64(buf + 24, 1n, true);
      return ERRNO_SUCCESS;
    }
    console.warn(`[wasi-fs-tauri] fd_filestat_get: fd ${fd} — returning ERRNO_NOTSUP`);
    return ERRNO_NOTSUP;
  }

  const imports: TauriFsImportsWithControl = {
    setMemory(mem: WebAssembly.Memory) {
      memory = mem;
    },

    fd_read,
    fd_write,
    poll_oneoff,

    // The remaining ~17 syscalls: stub with ERRNO_NOTSUP + warning.
    // T5 implements path_open, fd_close, and fd_filestat_get minimally for
    // virtual coreutils binary paths. T6/T7 will implement full file I/O.
    fd_pread: notImplemented("fd_pread"),
    fd_pwrite: notImplemented("fd_pwrite"),
    path_open,
    fd_close,
    fd_seek: notImplemented("fd_seek"),
    fd_tell: notImplemented("fd_tell"),
    fd_sync: notImplemented("fd_sync"),
    fd_datasync: notImplemented("fd_datasync"),
    fd_filestat_get,
    fd_filestat_set_size: notImplemented("fd_filestat_set_size"),
    fd_filestat_set_times: notImplemented("fd_filestat_set_times"),
    path_filestat_get: notImplemented("path_filestat_get"),
    path_filestat_set_times: notImplemented("path_filestat_set_times"),
    path_create_directory: notImplemented("path_create_directory"),
    path_remove_directory: notImplemented("path_remove_directory"),
    path_unlink_file: notImplemented("path_unlink_file"),
    path_rename: notImplemented("path_rename"),
    path_link: notImplemented("path_link"),
    path_readlink,
    fd_allocate: notImplemented("fd_allocate"),
    fd_fdstat_set_flags: notImplemented("fd_fdstat_set_flags"),
    fd_readdir: notImplemented("fd_readdir"),
  };

  return imports;
}

// ---------------------------------------------------------------------------
// wrapWithSuspending
// ---------------------------------------------------------------------------

/**
 * Wrap each async function in `imports` with `new WebAssembly.Suspending(fn)`.
 *
 * `WebAssembly.Suspending` is a JSPI primitive (Chromium 137+). When WASM
 * calls an import wrapped this way, JSPI suspends the WASM coroutine, awaits
 * the Promise, and resumes with the resolved value. The WASM sees a
 * synchronous call that blocks until complete.
 *
 * In environments without JSPI (older Chrome, Node, etc.) this throws at
 * construction time. BashToolEnv.initialize() probes `WebAssembly.promising`
 * at boot and skips ToolPool creation if JSPI is absent — so this function
 * should only be called in a JSPI-capable environment.
 *
 * Returns a plain `Record<string, unknown>` (not typed as
 * `Record<string, WebAssembly.Function>`) because `WebAssembly.Suspending` is
 * not in the standard TS lib yet.
 */
// The single source of truth for which WASI fs syscalls are JSPI-wrapped
// in the production overlay. Adding a syscall here means it will be installed;
// removing it means it falls through to the shim's default (which busy-spins
// for poll_oneoff, or behaves correctly for everything else).
//
// Only poll_oneoff is wired for Phase 3b/T4b:
//   - All other WASI fs syscalls (fd_read, fd_write, path_open, fd_close, etc.)
//     are intentionally left to the shim's synchronous Fd-table dispatch. The
//     shim correctly routes MemFS, ConsoleStdout (stdout/stderr forwarding), and
//     stdin fds without needing JSPI.
//   - We cannot dispatch at the syscall level to selectively replace only
//     Tauri-backed /work fds — we don't know the fd→preopen mapping without the
//     shim's Fd table. The correct approach (TODO phase-3b/T5) is to implement a
//     Tauri-backed Fd class inside browser_wasi_shim, not to wholesale override
//     syscalls here.
//   - poll_oneoff is the exception: the shim's built-in busy-spin blocks the JS
//     event loop. Our async override uses setTimeout so the WASM coroutine
//     suspends via JSPI while waiting, allowing Worker message-queue processing.
//
// When Phase 3c wires in the 22 fs syscalls, add their names here.
export const WIRED_SYSCALLS: ReadonlyArray<keyof TauriFsImports> = [
  "poll_oneoff",
  "path_readlink",
] as const;

export function wrapWithSuspending(
  imports: TauriFsImports,
): Record<string, unknown> {
  const SuspendingCtor = (WebAssembly as Record<string, unknown>)["Suspending"] as
    | (new (fn: (...args: unknown[]) => Promise<unknown>) => unknown)
    | undefined;

  if (!SuspendingCtor) {
    // Fail fast: this function must only be called in a JSPI-capable
    // environment. Returning unwrapped async functions would silently break
    // the WASM execution (JSPI suspension wouldn't happen).
    throw new Error(
      "wrapWithSuspending: WebAssembly.Suspending is not available. " +
        "JSPI requires Chromium 137+ with --enable-features=WebAssemblyJSPI. " +
        "Check BashToolEnv.degraded before calling ToolPool.",
    );
  }

  const result: Record<string, unknown> = {};
  const importKeys = WIRED_SYSCALLS;

  for (const key of importKeys) {
    const fn = imports[key];
    result[key] = new SuspendingCtor(fn as (...args: unknown[]) => Promise<unknown>);
  }

  return result;
}
