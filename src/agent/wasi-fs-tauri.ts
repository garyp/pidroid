// Phase 3b/T4b — JSPI-wrapped Tauri-backed WASI fs imports.
//
// Overview
// --------
// browser_wasi_shim's wasiImport handles all WASI syscalls synchronously
// against its in-memory Fd table. When a WASM module calls fd_read/fd_write
// on a file descriptor that maps to a Tauri-backed preopen (e.g. "/"), we
// need to bridge into Tauri's async fs_bridge commands. JSPI makes this
// transparent to the WASM: the JS-side async function suspends the WASM
// coroutine while awaiting Tauri, then resumes it with the result.
//
// Path routing is driven by the `preopens` map passed to buildTauriFsImports:
//   - "memfs" entries (e.g. "/tmp") → per-process MemFsRoot in the fd table
//   - "tauri" entries (e.g. "/") → Tauri fs_bridge (sandbox-enforced on Rust side)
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
import { getProcessState, normalizePath } from "./wasi-process-table";
import { resolveToModule } from "./coreutils-dispatch";

// Re-export the invoke type so callers can inject a mock in tests.
export type InvokeFn = typeof TauriInvoke;

// ---------------------------------------------------------------------------
// WASI errno — I/O error (generic)
// ---------------------------------------------------------------------------

/** WASI errno — input/output error */
const ERRNO_IO = 29;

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
/** WASI errno — no such file or directory */
const ERRNO_NOENT = 44;
/** WASI errno — file exists */
const ERRNO_EXIST = 20;
/** WASI errno — is a directory */
const ERRNO_ISDIR = 31;
/** WASI errno — not a directory */
const ERRNO_NOTDIR = 54;
/** WASI errno — directory not empty */
const ERRNO_NOTEMPTY = 55;
/** WASI errno — permission denied */
const ERRNO_PERM = 63;
/** WASI errno — invalid seek on stream/pipe */
const ERRNO_SPIPE = 70;

// ---------------------------------------------------------------------------
// WASI oflags bits (path_open)
// ---------------------------------------------------------------------------

/** Create file if it does not exist */
const O_CREAT = 0x0001;
/** Fail if file already exists */
const O_EXCL = 0x0004;
/** Truncate file to length 0 */
const O_TRUNC = 0x0008;
/** Open as directory */
const O_DIRECTORY = 0x0002;

// ---------------------------------------------------------------------------
// WASI filestat layout helpers
// ---------------------------------------------------------------------------

/** WASI filetype: regular file */
const FILETYPE_REGULAR_FILE = 4;
/** WASI filetype: directory */
const FILETYPE_DIRECTORY = 3;

/**
 * Write a WASI wasi_filestat_t struct (64 bytes) into the memory view at `buf`.
 *
 * Layout (all little-endian):
 *   offset  0: dev       u64 (device ID — 0)
 *   offset  8: ino       u64 (inode — simple sequential number)
 *   offset 16: filetype  u8  (3=dir, 4=file)
 *   offset 17: padding   u8[7]
 *   offset 24: nlink     u64 (link count — 1)
 *   offset 32: size      u64 (byte size)
 *   offset 40: atim      u64 (access time, nanoseconds)
 *   offset 48: mtim      u64 (modification time, nanoseconds)
 *   offset 56: ctim      u64 (change time, nanoseconds)
 */
function writeFilestat(
  view: DataView,
  buf: number,
  opts: {
    ino?: bigint;
    filetype: number;
    size?: bigint;
    mtimeMs?: number;
  },
): void {
  // Zero the entire 64-byte struct first.
  new Uint8Array(view.buffer, buf, 64).fill(0);
  view.setBigUint64(buf + 0, 0n, true);                          // dev
  view.setBigUint64(buf + 8, opts.ino ?? 1n, true);              // ino
  view.setUint8(buf + 16, opts.filetype);                        // filetype
  view.setBigUint64(buf + 24, 1n, true);                         // nlink
  view.setBigUint64(buf + 32, opts.size ?? 0n, true);            // size
  const mtimNs = BigInt(Math.round((opts.mtimeMs ?? 0) * 1_000_000));
  view.setBigUint64(buf + 40, mtimNs, true);                     // atim
  view.setBigUint64(buf + 48, mtimNs, true);                     // mtim
  view.setBigUint64(buf + 56, mtimNs, true);                     // ctim
}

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

// ---------------------------------------------------------------------------
// Tauri error → WASI errno mapping
// ---------------------------------------------------------------------------

/**
 * Map a Tauri fs_bridge error string to the appropriate WASI errno.
 *
 * The most important case for T8 is the approval-required error emitted by
 * `approval_policy.rs` when a write hits a dangerous path without a valid
 * approval token. The exact format is:
 *
 *   NeedsApproval:{token}:{action}:{target}
 *
 * e.g. `NeedsApproval:abc123:write_extensions:extensions/foo.ts`
 *
 * This must map to ERRNO_PERM (63) so WASM callers get "permission denied"
 * rather than the generic ERRNO_IO.
 *
 * "Fail fast, fail clear": every recognisable error class maps to a specific
 * errno. Unrecognised errors fall through to ERRNO_IO.
 */
export function mapTauriError(err: string): number {
  // Approval-required: emitted by approval_policy.rs check() as
  // "NeedsApproval:{token}:{action}:{target}". The string may be prefixed
  // with "Error: " when a JS Error object is stringified via String(err).
  // Must be checked first, before the generic permission-denied patterns below.
  if (/NeedsApproval:/i.test(err)) return ERRNO_PERM;

  const lower = err.toLowerCase();
  if (
    lower.includes("not found") ||
    lower.includes("no such file") ||
    lower.includes("enoent")
  ) {
    return ERRNO_NOENT;
  }
  if (
    lower.includes("permission denied") ||
    lower.includes("access denied") ||
    lower.includes("eperm") ||
    lower.includes("escapes sandbox") ||
    lower.includes("dangerous path")
  ) {
    return ERRNO_PERM;
  }
  if (lower.includes("already exists") || lower.includes("eexist")) {
    return ERRNO_EXIST;
  }
  if (lower.includes("not a directory") || lower.includes("enotdir")) {
    return ERRNO_NOTDIR;
  }
  if (lower.includes("is a directory") || lower.includes("eisdir")) {
    return ERRNO_ISDIR;
  }
  return ERRNO_IO;
}

// Keep the old name as an alias so no call sites need updating.
const tauriErrToErrno = mapTauriError;

// ---------------------------------------------------------------------------
// Path translation: WASI virtual path → Tauri-relative path
// ---------------------------------------------------------------------------

/**
 * Translate a WASI virtual path (e.g. "/work/foo.txt") to the absolute path
 * that Tauri's fs_bridge expects. The mount registry in fs_bridge.rs requires
 * paths starting with "/" and rejects relative forms.
 */
function toTauriPath(absPath: string): string {
  return absPath || "/";
}

// ---------------------------------------------------------------------------
// Tauri DirEntry / FileStats shapes
// ---------------------------------------------------------------------------

interface TauriDirEntry {
  name: string;
  is_file: boolean;
  is_dir: boolean;
  size: number;
}

interface TauriFileStats {
  is_file: boolean;
  is_dir: boolean;
  size: number;
  modified_ms?: number;
}

/**
 * Build async implementations of WASI fs syscalls backed by Tauri's fs_bridge.
 *
 * Call `setMemory(instance.exports.memory)` immediately after
 * `WebAssembly.instantiate` returns so fd_read/fd_write can access the linear
 * memory buffer.
 *
 * Pass `invokeFn` to enable real Tauri-backed file I/O (T7). In tests,
 * inject a fake invoke to mock Tauri commands without a real Tauri runtime.
 * When `invokeFn` is omitted, Tauri-path operations return ERRNO_NOTSUP.
 *
 * Pass `preopens` to drive path routing from the mount registry. When omitted
 * or empty (child spawn workers), all non-memfs paths are treated as Tauri
 * paths — the invokeFn guard still returns ERRNO_NOTSUP if no invoke channel
 * is available.
 */
export function buildTauriFsImports(
  invokeFn?: InvokeFn,
  preopens?: Readonly<Record<string, "memfs" | "tauri">>,
): TauriFsImportsWithControl {
  // Linear memory, set after instantiation via setMemory().
  let memory: WebAssembly.Memory | null = null;

  // ---------------------------------------------------------------------------
  // Preopens-driven path routing helpers
  // ---------------------------------------------------------------------------

  // Returns true if `absPath` is equal to `mountPrefix` or lives under it.
  // Special case: "/" matches everything.
  function pathUnderMount(absPath: string, mountPrefix: string): boolean {
    if (mountPrefix === "/") return true;
    return absPath === mountPrefix || absPath.startsWith(mountPrefix + "/");
  }

  // Check if `absPath` is under the root of any preopen with "memfs" kind.
  // This replaces the hardcoded "/tmp" and "/tmp/..." check.
  //
  // Falls back to hardcoded behavior when preopens is not provided or empty
  // (preserves backward compat for tests and child spawn workers).
  function isMemfsPath(absPath: string): boolean {
    if (!preopens || Object.keys(preopens).length === 0) {
      return absPath === "/tmp" || absPath.startsWith("/tmp/");
    }
    for (const [prefix, kind] of Object.entries(preopens)) {
      if (kind === "memfs" && pathUnderMount(absPath, prefix)) {
        return true;
      }
    }
    return false;
  }

  // Check if `absPath` is under the root of any preopen with "tauri" kind,
  // and is NOT a memfs path (memfs takes precedence).
  // When preopens is empty (child spawn workers), all non-memfs paths are
  // treated as Tauri paths so child processes can access the sandbox root.
  // The invokeFn guard in path_open/fd_read/fd_write returns ERRNO_NOTSUP when
  // invokeFn is absent, so the fallback is safe without a real invoke channel.
  function isTauriPath(absPath: string): boolean {
    if (isMemfsPath(absPath)) return false;
    if (!preopens || Object.keys(preopens).length === 0) {
      return true;
    }
    for (const [prefix, kind] of Object.entries(preopens)) {
      if (kind === "tauri" && pathUnderMount(absPath, prefix)) {
        return true;
      }
    }
    return false;
  }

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

  // ---------------------------------------------------------------------------
  // Helper: read all iovec data from WASM memory into a concatenated Uint8Array.
  // ---------------------------------------------------------------------------

  function collectIovecs(iovsPtr: number, iovsLen: number): Uint8Array {
    const view = getMemView();
    const bytes = getMemBytes();
    const chunks: Uint8Array[] = [];
    for (let i = 0; i < iovsLen; i++) {
      const entryPtr = iovsPtr + i * 8;
      const bufPtr = view.getUint32(entryPtr, true);
      const bufLen = view.getUint32(entryPtr + 4, true);
      chunks.push(bytes.subarray(bufPtr, bufPtr + bufLen));
    }
    const total = chunks.reduce((n, c) => n + c.length, 0);
    const out = new Uint8Array(total);
    let off = 0;
    for (const c of chunks) {
      out.set(c, off);
      off += c.length;
    }
    return out;
  }

  // ---------------------------------------------------------------------------
  // Helper: scatter-read bytes into iovec buffers. Returns number of bytes written.
  // ---------------------------------------------------------------------------

  function scatterToIovecs(
    iovsPtr: number,
    iovsLen: number,
    data: Uint8Array,
  ): number {
    const view = getMemView();
    const mem = getMemBytes();
    let dataOff = 0;
    for (let i = 0; i < iovsLen; i++) {
      if (dataOff >= data.length) break;
      const entryPtr = iovsPtr + i * 8;
      const bufPtr = view.getUint32(entryPtr, true);
      const bufLen = view.getUint32(entryPtr + 4, true);
      const toWrite = Math.min(bufLen, data.length - dataOff);
      mem.set(data.subarray(dataOff, dataOff + toWrite), bufPtr);
      dataOff += toWrite;
    }
    return dataOff;
  }

  // ---- fd_write: write iovec buffers from WASM memory -----------------
  //
  // T6: routes by fd kind via FdTable:
  //   stdout/stderr  → FdTable.write() (postMessage callback)
  //   memfs-file     → FdTable.write() (MemFS node)
  //   work-file      → ERRNO_NOTSUP (T7)
  //   stdin/preopen-dir/pipe/virtual-binary → ERRNO_BADF
  //   unknown fd     → ERRNO_BADF
  async function fd_write(
    fd: number,
    iovsPtr: number,
    iovsLen: number,
    nwrittenPtr: number,
  ): Promise<number> {
    const view = getMemView();
    const ps = getProcessState();
    const entry = ps.fdTable.getEntry(fd);

    if (entry === undefined) {
      console.warn(`[wasi-fs-tauri] fd_write: fd ${fd} not in fd table — ERRNO_BADF`);
      view.setUint32(nwrittenPtr, 0, true);
      return ERRNO_BADF;
    }

    if (
      entry.kind === "stdout" ||
      entry.kind === "stderr" ||
      entry.kind === "memfs-file"
    ) {
      const data = collectIovecs(iovsPtr, iovsLen);
      try {
        const n = ps.fdTable.write(fd, data);
        view.setUint32(nwrittenPtr, n, true);
        return ERRNO_SUCCESS;
      } catch (e) {
        console.warn(`[wasi-fs-tauri] fd_write: write threw: ${String(e)}`);
        view.setUint32(nwrittenPtr, 0, true);
        return ERRNO_BADF;
      }
    }

    if (entry.kind === "work-file") {
      if (!invokeFn) {
        // No invoke function injected — caller must provide one for /work I/O.
        view.setUint32(nwrittenPtr, 0, true);
        return ERRNO_NOTSUP;
      }
      const data = collectIovecs(iovsPtr, iovsLen);
      // Ensure cachedContents is initialised before writing.
      if (entry.cachedContents === undefined) {
        // Load existing file contents so we can do byte-accurate overwrites.
        try {
          const existing: string = await invokeFn("fs_read_file", { path: toTauriPath(entry.path) });
          entry.cachedContents = new TextEncoder().encode(existing);
        } catch {
          // File may not exist yet — start with empty buffer.
          entry.cachedContents = new Uint8Array(0);
        }
      }
      const end = entry.offset + data.length;
      if (end > entry.cachedContents.length) {
        const grown = new Uint8Array(end);
        grown.set(entry.cachedContents);
        entry.cachedContents = grown;
      }
      entry.cachedContents.set(data, entry.offset);
      entry.offset = end;
      entry.dirty = true;
      view.setUint32(nwrittenPtr, data.length, true);
      return ERRNO_SUCCESS;
    }

    // stdin, preopen-dir, pipe, virtual-binary: cannot write.
    view.setUint32(nwrittenPtr, 0, true);
    return ERRNO_BADF;
  }

  // ---- fd_read: read iovec buffers into WASM memory -------------------
  //
  // T6: routes by fd kind via FdTable:
  //   stdin          → FdTable.read() (drain chunks)
  //   memfs-file     → FdTable.read() (read from MemFS node at current offset)
  //   work-file      → ERRNO_NOTSUP (T7)
  //   stdout/stderr/preopen-dir/pipe/virtual-binary → ERRNO_BADF
  //   unknown fd     → ERRNO_BADF
  async function fd_read(
    fd: number,
    iovsPtr: number,
    iovsLen: number,
    nreadPtr: number,
  ): Promise<number> {
    const view = getMemView();
    const ps = getProcessState();
    const entry = ps.fdTable.getEntry(fd);

    if (entry === undefined) {
      console.warn(`[wasi-fs-tauri] fd_read: fd ${fd} not in fd table — ERRNO_BADF`);
      view.setUint32(nreadPtr, 0, true);
      return ERRNO_BADF;
    }

    if (entry.kind === "stdin" || entry.kind === "memfs-file") {
      // Compute total capacity of the iovec array so we don't read more than fits.
      const memView = getMemView();
      let totalCap = 0;
      for (let i = 0; i < iovsLen; i++) {
        totalCap += memView.getUint32(iovsPtr + i * 8 + 4, true);
      }
      const result = ps.fdTable.read(fd, totalCap);
      if (result === "EOF") {
        view.setUint32(nreadPtr, 0, true);
        return ERRNO_SUCCESS; // EOF = 0 bytes
      }
      const n = scatterToIovecs(iovsPtr, iovsLen, result);
      view.setUint32(nreadPtr, n, true);
      return ERRNO_SUCCESS;
    }

    if (entry.kind === "work-file") {
      if (!invokeFn) {
        view.setUint32(nreadPtr, 0, true);
        return ERRNO_NOTSUP;
      }
      // Lazily load and cache the full file contents on first read.
      if (entry.cachedContents === undefined) {
        try {
          const content: string = await invokeFn("fs_read_file", { path: toTauriPath(entry.path) });
          entry.cachedContents = new TextEncoder().encode(content);
        } catch (err) {
          console.warn(`[wasi-fs-tauri] fd_read work-file: ${String(err)}`);
          view.setUint32(nreadPtr, 0, true);
          return tauriErrToErrno(String(err));
        }
      }
      const contents = entry.cachedContents;
      if (entry.offset >= contents.length) {
        // EOF
        view.setUint32(nreadPtr, 0, true);
        return ERRNO_SUCCESS;
      }
      const remaining = contents.subarray(entry.offset);
      const n = scatterToIovecs(iovsPtr, iovsLen, remaining);
      entry.offset += n;
      view.setUint32(nreadPtr, n, true);
      return ERRNO_SUCCESS;
    }

    // stdout, stderr, preopen-dir, pipe, virtual-binary: cannot read.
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
  // T6 implementation:
  //   - Virtual coreutils binary paths (e.g. /usr/bin/ls) → virtual-binary fd (T5)
  //   - memfs preopens (default: /tmp/...) → MemFS-backed fd
  //   - tauri preopens (default: /work/...; with preopens: "/" → all paths) → work-file fd (real I/O is T7)
  //   - Paths not matched by any preopen → ERRNO_NOTSUP
  //
  // oflags bits used:
  //   O_CREAT     (0x1): create if not exists
  //   O_DIRECTORY (0x2): open as directory
  //   O_EXCL      (0x4): fail if exists (requires O_CREAT)
  //   O_TRUNC     (0x8): truncate to 0 on open
  async function path_open(
    dirfd: number,
    _dirflags: number,
    pathPtr: number,
    pathLen: number,
    oflags: number,
    _fsRightsBase: bigint,
    _fsRightsInheriting: bigint,
    _fdflags: number,
    openedFdPtr: number,
  ): Promise<number> {
    const mem = getMemory();
    const pathBytes = new Uint8Array(mem.buffer, pathPtr, pathLen);
    const relPath = new TextDecoder().decode(pathBytes);

    // Resolve against the dirfd's vpath to produce an absolute path.
    const ps = getProcessState();
    let absPath: string;
    const dirEntry = ps.fdTable.getEntry(dirfd);
    if (dirEntry === undefined) {
      return ERRNO_BADF;
    }
    if (dirEntry.kind === "preopen-dir") {
      try {
        absPath = normalizePath(dirEntry.vpath, relPath);
      } catch {
        return ERRNO_INVAL;
      }
    } else if (dirEntry.kind === "memfs-file") {
      // Shouldn't normally happen but be defensive.
      return ERRNO_NOTDIR;
    } else {
      // Resolve relative to cwd for fds we can't determine a dir from.
      try {
        absPath = normalizePath(ps.cwd, relPath);
      } catch {
        return ERRNO_INVAL;
      }
    }

    // Check if this is a virtual coreutils binary path.
    const resolved = resolveToModule(absPath);
    if (resolved !== null) {
      const fd = ps.fdTable.openVirtualBinary(resolved.argv0);
      new DataView(mem.buffer).setUint32(openedFdPtr, fd, true);
      return ERRNO_SUCCESS;
    }

    const wantDir = (oflags & O_DIRECTORY) !== 0;
    const wantCreate = (oflags & O_CREAT) !== 0;
    const wantExcl = (oflags & O_EXCL) !== 0;
    const wantTrunc = (oflags & O_TRUNC) !== 0;

    // MemFS-backed: preopens with "memfs" kind (default: /tmp and its subtree).
    if (isMemfsPath(absPath)) {
      const memfs = ps.fdTable.memfsRoot;
      const existing = memfs.resolve(absPath);

      if (wantDir) {
        // Opening a directory fd for readdir.
        if (existing === undefined) {
          if (wantCreate) {
            try {
              memfs.create(absPath, "dir");
            } catch (e) {
              const msg = String(e);
              if (msg.includes("already exists")) return ERRNO_EXIST;
              return ERRNO_INVAL;
            }
          } else {
            return ERRNO_NOENT;
          }
        } else if (existing.kind !== "dir") {
          return ERRNO_NOTDIR;
        }
        // Allocate a preopen-dir-style fd for this directory.
        const fd = ps.fdTable.allocateFd({ kind: "preopen-dir", vpath: absPath });
        new DataView(mem.buffer).setUint32(openedFdPtr, fd, true);
        return ERRNO_SUCCESS;
      }

      // Regular file open.
      if (existing === undefined) {
        if (!wantCreate) return ERRNO_NOENT;
        // mkdir -p parents, create empty file.
        try {
          memfs.create(absPath, "file");
        } catch (e) {
          const msg = String(e);
          if (msg.includes("already exists")) return ERRNO_EXIST;
          return ERRNO_INVAL;
        }
      } else {
        if (wantCreate && wantExcl) return ERRNO_EXIST;
        if (existing.kind === "dir") return ERRNO_ISDIR;
      }

      // Re-resolve to get the node after possible creation.
      const node = memfs.resolve(absPath);
      if (!node || node.kind !== "file") return ERRNO_NOENT;

      if (wantTrunc) {
        node.contents = new Uint8Array(0);
        node.mtimeMs = Date.now();
      }

      const fd = ps.fdTable.allocateFd({ kind: "memfs-file", node, offset: 0 });
      new DataView(mem.buffer).setUint32(openedFdPtr, fd, true);
      return ERRNO_SUCCESS;
    }

    // Tauri-backed paths (e.g. "/" → sandbox) → work-file fd (real I/O via invokeFn).
    //
    // Security note (Phase 3c deferred item 2): there is no JS-side prompt here
    // for writes to dangerous sub-paths such as /extensions/foo.ts.  This is
    // intentional — the actual security boundary is Rust.  When path_open
    // creates a new file it calls `fs_write_file`; when a child WASM flushes
    // a dirty work-file fd it calls `fs_write_file` or `fd_sync`.  Both
    // dispatch through Tauri into `fs_bridge::fs_write_file`, which calls
    // `enforce_approval` before touching disk.  A missing or forged approval
    // token makes the Rust call return `NeedsApproval:…`, which
    // `tauriErrToErrno` maps to ERRNO_PERM (63) — tested in
    // tests/wasi-fs-impl.test.ts ("T8: path_open dangerous path").
    // A JS-side check would be defence-in-depth UX only; it is deferred.
    if (isTauriPath(absPath)) {
      if (!invokeFn) return ERRNO_NOTSUP;
      if (wantDir) {
        // Opening a directory fd for fd_readdir — allocate a preopen-dir entry.
        if (invokeFn) {
          // Verify the directory exists (or create it if O_CREAT).
          try {
            const stats: TauriFileStats = await invokeFn("fs_stat", { path: toTauriPath(absPath) });
            if (!stats.is_dir) return ERRNO_NOTDIR;
          } catch (err) {
            if (wantCreate) {
              try {
                await invokeFn("fs_mkdir", { path: toTauriPath(absPath) });
              } catch (mkErr) {
                return tauriErrToErrno(String(mkErr));
              }
            } else {
              return tauriErrToErrno(String(err));
            }
          }
        }
        const fd = ps.fdTable.allocateFd({ kind: "preopen-dir", vpath: absPath });
        new DataView(mem.buffer).setUint32(openedFdPtr, fd, true);
        return ERRNO_SUCCESS;
      }

      // Regular file open.
      if (invokeFn) {
        let fileExists = false;
        try {
          fileExists = await invokeFn("fs_exists", { path: toTauriPath(absPath) });
        } catch (err) {
          return tauriErrToErrno(String(err));
        }

        if (!fileExists) {
          if (!wantCreate) return ERRNO_NOENT;
          // Create empty file.
          try {
            await invokeFn("fs_write_file", { path: toTauriPath(absPath), content: "" });
          } catch (err) {
            return tauriErrToErrno(String(err));
          }
        } else {
          if (wantCreate && wantExcl) return ERRNO_EXIST;
          if (wantTrunc) {
            // Truncate by writing empty content.
            try {
              await invokeFn("fs_write_file", { path: toTauriPath(absPath), content: "" });
            } catch (err) {
              return tauriErrToErrno(String(err));
            }
          }
        }
      }

      // Allocate the work-file fd. Offset starts at 0; cachedContents lazily loaded on read.
      const fd = ps.fdTable.allocateFd({ kind: "work-file", path: absPath, offset: 0 });
      new DataView(mem.buffer).setUint32(openedFdPtr, fd, true);
      return ERRNO_SUCCESS;
    }

    // Path not matched by any preopen — not accessible via WASI.
    console.warn(`[wasi-fs-tauri] path_open: "${absPath}" — no preopen match, returning ERRNO_NOTSUP`);
    return ERRNO_NOTSUP;
  }

  // ---- fd_close: close a file descriptor ------------------------------
  //
  // T6: closes any fd that exists in the process fd table.
  // System fds (stdin/stdout/stderr/preopen-dir for the initial 6) succeed
  // silently — wash's cleanup loops call fd_close on them and we must not
  // fail. Dynamically-opened fds (memfs-file, work-file, virtual-binary,
  // dynamic preopen-dir) are removed from the table.
  //
  // T7: for work-file fds, flush dirty cached contents to Tauri before closing.
  async function fd_close(fd: number): Promise<number> {
    const ps = getProcessState();
    const entry = ps.fdTable.getEntry(fd);
    if (entry === undefined) {
      console.warn(`[wasi-fs-tauri] fd_close: fd ${fd} not in fd table — returning ERRNO_BADF`);
      return ERRNO_BADF;
    }
    // Flush dirty work-file before closing.
    if (entry.kind === "work-file" && entry.dirty && entry.cachedContents !== undefined && invokeFn) {
      const content = new TextDecoder().decode(entry.cachedContents);
      try {
        await invokeFn("fs_write_file", { path: toTauriPath(entry.path), content });
      } catch (err) {
        console.warn(`[wasi-fs-tauri] fd_close: failed to flush work-file ${entry.path}: ${String(err)}`);
        // Don't remove fd from table — let caller decide. Return the mapped errno.
        return tauriErrToErrno(String(err));
      }
      entry.dirty = false;
    }
    // For non-initial fds (fd >= 6), remove from table.
    if (fd >= 6) {
      ps.fdTable.close(fd);
    }
    // Initial fds (0-5): succeed silently — closing them is a no-op.
    return ERRNO_SUCCESS;
  }

  // ---- fd_filestat_get: stat a file descriptor -----------------------
  //
  // T6: handles all known fd kinds.
  //   virtual-binary  → regular file, size 0
  //   memfs-file      → regular file, real size and mtime
  //   preopen-dir     → directory, size 0
  //   stdin/pipe      → regular file, size 0
  //   stdout/stderr   → regular file, size 0
  //   work-file       → regular file, size 0 (T7 for real stat)
  async function fd_filestat_get(fd: number, buf: number): Promise<number> {
    const ps = getProcessState();
    const entry = ps.fdTable.getEntry(fd);
    if (entry === undefined) {
      console.warn(`[wasi-fs-tauri] fd_filestat_get: fd ${fd} not in table — ERRNO_BADF`);
      return ERRNO_BADF;
    }
    const mem = getMemory();
    const view = new DataView(mem.buffer);

    switch (entry.kind) {
      case "memfs-file":
        writeFilestat(view, buf, {
          filetype: FILETYPE_REGULAR_FILE,
          size: BigInt(entry.node.contents.length),
          mtimeMs: entry.node.mtimeMs,
        });
        return ERRNO_SUCCESS;

      case "preopen-dir":
        writeFilestat(view, buf, { filetype: FILETYPE_DIRECTORY });
        return ERRNO_SUCCESS;

      case "virtual-binary":
      case "stdin":
      case "stdout":
      case "stderr":
      case "pipe":
        writeFilestat(view, buf, { filetype: FILETYPE_REGULAR_FILE });
        return ERRNO_SUCCESS;

      case "work-file": {
        // T7: if contents are cached, use their length; otherwise call fs_stat.
        if (entry.cachedContents !== undefined) {
          writeFilestat(view, buf, {
            filetype: FILETYPE_REGULAR_FILE,
            size: BigInt(entry.cachedContents.length),
          });
          return ERRNO_SUCCESS;
        }
        if (invokeFn) {
          try {
            const stats: TauriFileStats = await invokeFn("fs_stat", { path: toTauriPath(entry.path) });
            writeFilestat(view, buf, {
              filetype: stats.is_dir ? FILETYPE_DIRECTORY : FILETYPE_REGULAR_FILE,
              size: BigInt(stats.size),
              mtimeMs: stats.modified_ms,
            });
            return ERRNO_SUCCESS;
          } catch (err) {
            console.warn(`[wasi-fs-tauri] fd_filestat_get work-file: ${String(err)}`);
            return tauriErrToErrno(String(err));
          }
        }
        // No invokeFn: return 0-size stub so callers don't error.
        writeFilestat(view, buf, { filetype: FILETYPE_REGULAR_FILE });
        return ERRNO_SUCCESS;
      }
    }
  }

  // ---- fd_seek: adjust seek position on a file descriptor -----------
  //
  // T6: routes via FdTable.seek() which handles SEEK_SET/CUR/END for
  // memfs-file and work-file fds, returns ERRNO_SPIPE for streams.
  async function fd_seek(
    fd: number,
    offset: bigint,
    whence: number,
    newOffsetPtr: number,
  ): Promise<number> {
    const view = getMemView();
    const ps = getProcessState();
    const entry = ps.fdTable.getEntry(fd);
    if (entry === undefined) {
      view.setBigUint64(newOffsetPtr, 0n, true);
      return ERRNO_BADF;
    }

    // Stream fds (stdin/stdout/stderr/pipe): return SPIPE per WASI spec.
    if (
      entry.kind === "stdin" ||
      entry.kind === "stdout" ||
      entry.kind === "stderr" ||
      entry.kind === "pipe"
    ) {
      view.setBigUint64(newOffsetPtr, 0n, true);
      return ERRNO_SPIPE;
    }

    // preopen-dir: can't seek on a directory.
    if (entry.kind === "preopen-dir") {
      view.setBigUint64(newOffsetPtr, 0n, true);
      return ERRNO_ISDIR;
    }

    // virtual-binary: not seekable.
    if (entry.kind === "virtual-binary") {
      view.setBigUint64(newOffsetPtr, 0n, true);
      return ERRNO_SPIPE;
    }

    // For work-file SEEK_END, ensure cachedContents are loaded so the process
    // table's seek() knows the actual file size. This is necessary for append
    // operations (e.g. `echo hi >> /work/file.txt`).
    const SEEK_END_WHENCE = 2;
    if (entry.kind === "work-file" && whence === SEEK_END_WHENCE && entry.cachedContents === undefined && invokeFn) {
      try {
        const content: string = await invokeFn("fs_read_file", { path: toTauriPath(entry.path) });
        entry.cachedContents = new TextEncoder().encode(content);
      } catch {
        // File doesn't exist yet — size is 0; allow seek to proceed with empty contents.
        entry.cachedContents = new Uint8Array(0);
      }
    }

    // memfs-file or work-file.
    try {
      const newOffset = ps.fdTable.seek(fd, Number(offset), whence);
      if (newOffset === ERRNO_SPIPE) {
        view.setBigUint64(newOffsetPtr, 0n, true);
        return ERRNO_SPIPE;
      }
      view.setBigUint64(newOffsetPtr, BigInt(newOffset), true);
      return ERRNO_SUCCESS;
    } catch (e) {
      console.warn(`[wasi-fs-tauri] fd_seek: ${String(e)}`);
      view.setBigUint64(newOffsetPtr, 0n, true);
      return ERRNO_INVAL;
    }
  }

  // ---- fd_readdir: iterate directory entries -------------------------
  //
  // T6: for MemFS preopen-dir fds, writes WASI dirent entries into bufPtr.
  // work-dir fds return ERRNO_NOTSUP (T7).
  //
  // WASI dirent layout (per entry):
  //   offset  0: d_next    u64 (cookie for next entry = current index + 1)
  //   offset  8: d_ino     u64 (inode number)
  //   offset 16: d_namlen  u32 (byte length of name)
  //   offset 20: d_type    u8  (3=dir, 4=file)
  //   offset 21: padding   u8[3]
  //   — followed by name bytes (d_namlen bytes, NOT null-terminated)
  //
  // cookie = 0 means start from the beginning.
  async function fd_readdir(
    fd: number,
    bufPtr: number,
    bufLen: number,
    cookie: bigint,
    nbufusedPtr: number,
  ): Promise<number> {
    const view = getMemView();
    const ps = getProcessState();
    const entry = ps.fdTable.getEntry(fd);

    if (entry === undefined) {
      view.setUint32(nbufusedPtr, 0, true);
      return ERRNO_BADF;
    }

    if (entry.kind !== "preopen-dir") {
      view.setUint32(nbufusedPtr, 0, true);
      return entry.kind === "memfs-file" || entry.kind === "work-file"
        ? ERRNO_NOTDIR
        : ERRNO_BADF;
    }

    // For tauri preopen-dir, call fs_readdir via Tauri.
    if (isTauriPath(entry.vpath)) {
      if (!invokeFn) {
        view.setUint32(nbufusedPtr, 0, true);
        return ERRNO_NOTSUP;
      }
      let tauriEntries: TauriDirEntry[];
      try {
        tauriEntries = await invokeFn("fs_readdir", { path: toTauriPath(entry.vpath) });
      } catch (err) {
        console.warn(`[wasi-fs-tauri] fd_readdir work-dir ${entry.vpath}: ${String(err)}`);
        view.setUint32(nbufusedPtr, 0, true);
        return tauriErrToErrno(String(err));
      }

      const mem2 = getMemBytes();
      const startIndex = Number(cookie);
      let bufOff = 0;

      for (let i = startIndex; i < tauriEntries.length; i++) {
        const dirEntry = tauriEntries[i]!;
        const nameBytes = new TextEncoder().encode(dirEntry.name);
        const entrySize = 24 + nameBytes.length;
        const remaining = bufLen - bufOff;

        if (remaining === 0) break;

        if (entrySize > remaining) {
          // The next complete entry doesn't fit. Write a partial dirent header
          // to signal "more entries available" (nbufused will equal bufLen).
          //
          // d_next is set to `i` (not i+1) so that if the consumer reads it
          // as the next cookie, it re-fetches from THIS entry rather than
          // skipping it. The consumer detects the entry as incomplete because
          // sizeof(dirent) + d_namlen > remaining bytes in the buffer.
          const base = bufPtr + bufOff;
          const headerBytes = Math.min(24, remaining);
          if (headerBytes >= 8) view.setBigUint64(base, BigInt(i), true);
          if (headerBytes >= 16) view.setBigUint64(base + 8, BigInt(i + 1), true);
          if (headerBytes >= 20) view.setUint32(base + 16, nameBytes.length, true);
          if (headerBytes >= 21) view.setUint8(base + 20, dirEntry.is_dir ? FILETYPE_DIRECTORY : FILETYPE_REGULAR_FILE);
          if (headerBytes >= 22) view.setUint8(base + 21, 0);
          if (headerBytes >= 23) view.setUint8(base + 22, 0);
          if (headerBytes >= 24) view.setUint8(base + 23, 0);
          bufOff = bufLen;
          break;
        }

        const base = bufPtr + bufOff;
        view.setBigUint64(base + 0, BigInt(i + 1), true);             // d_next
        view.setBigUint64(base + 8, BigInt(i + 1), true);             // d_ino
        view.setUint32(base + 16, nameBytes.length, true);            // d_namlen
        view.setUint8(base + 20, dirEntry.is_dir ? FILETYPE_DIRECTORY : FILETYPE_REGULAR_FILE); // d_type
        view.setUint8(base + 21, 0);
        view.setUint8(base + 22, 0);
        view.setUint8(base + 23, 0);
        mem2.set(nameBytes, base + 24);

        bufOff += entrySize;
      }

      view.setUint32(nbufusedPtr, bufOff, true);
      return ERRNO_SUCCESS;
    }

    // MemFS directory listing.
    let entries: [string, import("./wasi-fs-memfs").MemFsEntry][];
    try {
      entries = ps.fdTable.memfsRoot.list(entry.vpath);
    } catch {
      // vpath doesn't exist in MemFS (e.g., fresh /tmp with no children).
      view.setUint32(nbufusedPtr, 0, true);
      return ERRNO_SUCCESS; // empty listing — not an error
    }

    const mem = getMemBytes();
    const startIndex = Number(cookie);
    let bufOff = 0;

    for (let i = startIndex; i < entries.length; i++) {
      const [name, child] = entries[i]!;
      const nameBytes = new TextEncoder().encode(name);
      const entrySize = 24 + nameBytes.length;
      const remaining = bufLen - bufOff;

      if (remaining === 0) break;

      if (entrySize > remaining) {
        // Partial dirent header — signals more entries available (nbufused = bufLen).
        // d_next = i so consumer re-fetches from this entry on the next call.
        const base = bufPtr + bufOff;
        const headerBytes = Math.min(24, remaining);
        if (headerBytes >= 8) view.setBigUint64(base, BigInt(i), true);
        if (headerBytes >= 16) view.setBigUint64(base + 8, BigInt(i + 1), true);
        if (headerBytes >= 20) view.setUint32(base + 16, nameBytes.length, true);
        if (headerBytes >= 21) view.setUint8(base + 20, child.kind === "dir" ? FILETYPE_DIRECTORY : FILETYPE_REGULAR_FILE);
        if (headerBytes >= 22) view.setUint8(base + 21, 0);
        if (headerBytes >= 23) view.setUint8(base + 22, 0);
        if (headerBytes >= 24) view.setUint8(base + 23, 0);
        bufOff = bufLen;
        break;
      }

      const base = bufPtr + bufOff;
      // d_next (cookie for next entry)
      view.setBigUint64(base + 0, BigInt(i + 1), true);
      // d_ino (simple: use index + 1)
      view.setBigUint64(base + 8, BigInt(i + 1), true);
      // d_namlen
      view.setUint32(base + 16, nameBytes.length, true);
      // d_type
      view.setUint8(base + 20, child.kind === "dir" ? FILETYPE_DIRECTORY : FILETYPE_REGULAR_FILE);
      // padding
      view.setUint8(base + 21, 0);
      view.setUint8(base + 22, 0);
      view.setUint8(base + 23, 0);
      // name bytes
      mem.set(nameBytes, base + 24);

      bufOff += entrySize;
    }

    view.setUint32(nbufusedPtr, bufOff, true);
    return ERRNO_SUCCESS;
  }

  // ---- path_create_directory: mkdir on MemFS or Tauri sandbox ----------
  async function path_create_directory(
    dirfd: number,
    pathPtr: number,
    pathLen: number,
  ): Promise<number> {
    const mem = getMemory();
    const pathBytes = new Uint8Array(mem.buffer, pathPtr, pathLen);
    const relPath = new TextDecoder().decode(pathBytes);

    const ps = getProcessState();
    const dirEntry = ps.fdTable.getEntry(dirfd);
    if (dirEntry === undefined) return ERRNO_BADF;

    let base: string;
    if (dirEntry.kind === "preopen-dir") {
      base = dirEntry.vpath;
    } else {
      base = ps.cwd;
    }

    let absPath: string;
    try {
      absPath = normalizePath(base, relPath);
    } catch {
      return ERRNO_INVAL;
    }

    if (isMemfsPath(absPath)) {
      const existing = ps.fdTable.memfsRoot.resolve(absPath);
      if (existing !== undefined) return ERRNO_EXIST;
      try {
        ps.fdTable.memfsRoot.create(absPath, "dir");
      } catch {
        return ERRNO_INVAL;
      }
      return ERRNO_SUCCESS;
    }

    if (isTauriPath(absPath)) {
      if (!invokeFn) return ERRNO_NOTSUP;
      try {
        await invokeFn("fs_mkdir", { path: toTauriPath(absPath) });
        return ERRNO_SUCCESS;
      } catch (err) {
        console.warn(`[wasi-fs-tauri] path_create_directory tauri-path ${absPath}: ${String(err)}`);
        return tauriErrToErrno(String(err));
      }
    }

    return ERRNO_NOTSUP;
  }

  // ---- path_filestat_get: stat a path --------------------------------
  //
  // T6: resolve path and return stat. Dispatch priority:
  //   1. Virtual coreutils binary paths (e.g. /usr/bin/echo) → synthetic
  //      regular-file stat with size 0. wash calls path_filestat_get during
  //      PATH lookup to confirm the executable exists before calling
  //      wasi_ext_spawn; this must succeed so wash proceeds to spawn.
  //   2. MemFS paths (/tmp/...) → real stat from MemFsRoot.
  //   3. /work/... paths → ERRNO_NOTSUP (T7).
  //   4. Everything else → ERRNO_NOENT.
  async function path_filestat_get(
    dirfd: number,
    _dirflags: number,
    pathPtr: number,
    pathLen: number,
    filestatPtr: number,
  ): Promise<number> {
    const mem = getMemory();
    const pathBytes = new Uint8Array(mem.buffer, pathPtr, pathLen);
    const relPath = new TextDecoder().decode(pathBytes);

    const ps = getProcessState();
    const dirEntry = ps.fdTable.getEntry(dirfd);
    if (dirEntry === undefined) return ERRNO_BADF;

    let base: string;
    if (dirEntry.kind === "preopen-dir") {
      base = dirEntry.vpath;
    } else {
      base = ps.cwd;
    }

    let absPath: string;
    try {
      absPath = normalizePath(base, relPath);
    } catch {
      return ERRNO_INVAL;
    }

    // Virtual coreutils binary paths (e.g. /usr/bin/echo, /bin/ls).
    // Must be checked BEFORE the memfs/tauri dispatch so that paths like
    // "/usr/bin/echo" are recognised even when the "/" preopen is the dirfd.
    // wash calls path_filestat_get during PATH lookup to confirm the binary
    // exists and is a regular file before calling wasi_ext_spawn.
    if (resolveToModule(absPath) !== null) {
      const view = new DataView(mem.buffer);
      writeFilestat(view, filestatPtr, { filetype: FILETYPE_REGULAR_FILE });
      return ERRNO_SUCCESS;
    }

    if (isMemfsPath(absPath)) {
      const node = ps.fdTable.memfsRoot.resolve(absPath);
      if (node === undefined) return ERRNO_NOENT;

      const view = new DataView(mem.buffer);
      if (node.kind === "file") {
        writeFilestat(view, filestatPtr, {
          filetype: FILETYPE_REGULAR_FILE,
          size: BigInt(node.contents.length),
          mtimeMs: node.mtimeMs,
        });
      } else {
        writeFilestat(view, filestatPtr, {
          filetype: FILETYPE_DIRECTORY,
          mtimeMs: node.mtimeMs,
        });
      }
      return ERRNO_SUCCESS;
    }

    if (isTauriPath(absPath)) {
      if (!invokeFn) return ERRNO_NOTSUP;
      try {
        const stats: TauriFileStats = await invokeFn("fs_stat", { path: toTauriPath(absPath) });
        const view2 = new DataView(mem.buffer);
        writeFilestat(view2, filestatPtr, {
          filetype: stats.is_dir ? FILETYPE_DIRECTORY : FILETYPE_REGULAR_FILE,
          size: BigInt(stats.size),
          mtimeMs: stats.modified_ms,
        });
        return ERRNO_SUCCESS;
      } catch (err) {
        console.warn(`[wasi-fs-tauri] path_filestat_get tauri-path ${absPath}: ${String(err)}`);
        return tauriErrToErrno(String(err));
      }
    }

    return ERRNO_NOENT;
  }

  // ---- path_unlink_file: remove a file from MemFS --------------------
  //
  // T6: only handles /tmp paths. /work is T7.
  async function path_unlink_file(
    dirfd: number,
    pathPtr: number,
    pathLen: number,
  ): Promise<number> {
    const mem = getMemory();
    const pathBytes = new Uint8Array(mem.buffer, pathPtr, pathLen);
    const relPath = new TextDecoder().decode(pathBytes);

    const ps = getProcessState();
    const dirEntry = ps.fdTable.getEntry(dirfd);
    if (dirEntry === undefined) return ERRNO_BADF;

    const base = dirEntry.kind === "preopen-dir" ? dirEntry.vpath : ps.cwd;
    let absPath: string;
    try {
      absPath = normalizePath(base, relPath);
    } catch {
      return ERRNO_INVAL;
    }

    if (isMemfsPath(absPath)) {
      const node = ps.fdTable.memfsRoot.resolve(absPath);
      if (node === undefined) return ERRNO_NOENT;
      if (node.kind === "dir") return ERRNO_ISDIR;
      try {
        ps.fdTable.memfsRoot.remove(absPath);
      } catch (e) {
        console.warn(`[wasi-fs-tauri] path_unlink_file: ${String(e)}`);
        return ERRNO_PERM;
      }
      return ERRNO_SUCCESS;
    }

    if (isTauriPath(absPath)) {
      if (!invokeFn) return ERRNO_NOTSUP;
      try {
        await invokeFn("fs_remove", { path: toTauriPath(absPath) });
        return ERRNO_SUCCESS;
      } catch (err) {
        console.warn(`[wasi-fs-tauri] path_unlink_file tauri-path ${absPath}: ${String(err)}`);
        return tauriErrToErrno(String(err));
      }
    }

    return ERRNO_NOENT;
  }

  // ---- path_remove_directory: remove an empty directory from MemFS --
  //
  // T6: only handles /tmp paths. /work is T7.
  async function path_remove_directory(
    dirfd: number,
    pathPtr: number,
    pathLen: number,
  ): Promise<number> {
    const mem = getMemory();
    const pathBytes = new Uint8Array(mem.buffer, pathPtr, pathLen);
    const relPath = new TextDecoder().decode(pathBytes);

    const ps = getProcessState();
    const dirEntry = ps.fdTable.getEntry(dirfd);
    if (dirEntry === undefined) return ERRNO_BADF;

    const base = dirEntry.kind === "preopen-dir" ? dirEntry.vpath : ps.cwd;
    let absPath: string;
    try {
      absPath = normalizePath(base, relPath);
    } catch {
      return ERRNO_INVAL;
    }

    if (isMemfsPath(absPath)) {
      const node = ps.fdTable.memfsRoot.resolve(absPath);
      if (node === undefined) return ERRNO_NOENT;
      if (node.kind !== "dir") return ERRNO_NOTDIR;
      if (node.children.size > 0) return ERRNO_NOTEMPTY;
      try {
        ps.fdTable.memfsRoot.remove(absPath);
      } catch (e) {
        console.warn(`[wasi-fs-tauri] path_remove_directory: ${String(e)}`);
        return ERRNO_PERM;
      }
      return ERRNO_SUCCESS;
    }

    if (isTauriPath(absPath)) {
      if (!invokeFn) return ERRNO_NOTSUP;
      try {
        // Verify it's a directory before removing (WASI spec: ENOTDIR if not a dir).
        const stats: TauriFileStats = await invokeFn("fs_stat", { path: toTauriPath(absPath) });
        if (!stats.is_dir) return ERRNO_NOTDIR;
        await invokeFn("fs_remove", { path: toTauriPath(absPath) });
        return ERRNO_SUCCESS;
      } catch (err) {
        console.warn(`[wasi-fs-tauri] path_remove_directory tauri-path ${absPath}: ${String(err)}`);
        return tauriErrToErrno(String(err));
      }
    }

    return ERRNO_NOENT;
  }

  // ---- fd_sync / fd_datasync: flush dirty work-file to Tauri ------------
  //
  // T7: if the fd is a dirty work-file, write the cached contents to Tauri.
  // Other fd kinds succeed silently (nothing to sync).
  async function fd_sync(fd: number): Promise<number> {
    const ps = getProcessState();
    const entry = ps.fdTable.getEntry(fd);
    if (entry === undefined) return ERRNO_BADF;
    if (entry.kind === "work-file" && entry.dirty && entry.cachedContents !== undefined && invokeFn) {
      const content = new TextDecoder().decode(entry.cachedContents);
      try {
        await invokeFn("fs_write_file", { path: toTauriPath(entry.path), content });
        entry.dirty = false;
      } catch (err) {
        console.warn(`[wasi-fs-tauri] fd_sync work-file ${entry.path}: ${String(err)}`);
        return tauriErrToErrno(String(err));
      }
    }
    return ERRNO_SUCCESS;
  }

  const imports: TauriFsImportsWithControl = {
    setMemory(mem: WebAssembly.Memory) {
      memory = mem;
    },

    fd_read,
    fd_write,
    poll_oneoff,

    // Stubs that remain ERRNO_NOTSUP (not needed for MemFS tier, deferred or T7).
    fd_pread: notImplemented("fd_pread"),
    fd_pwrite: notImplemented("fd_pwrite"),
    path_open,
    fd_close,
    fd_seek,
    fd_tell: notImplemented("fd_tell"),
    fd_sync,
    fd_datasync: fd_sync, // fd_datasync has same contract as fd_sync
    fd_filestat_get,
    fd_filestat_set_size: notImplemented("fd_filestat_set_size"),
    fd_filestat_set_times: notImplemented("fd_filestat_set_times"),
    path_filestat_get,
    path_filestat_set_times: notImplemented("path_filestat_set_times"),
    path_create_directory,
    path_remove_directory,
    path_unlink_file,
    path_rename: notImplemented("path_rename"),
    path_link: notImplemented("path_link"),
    path_readlink,
    fd_allocate: notImplemented("fd_allocate"),
    fd_fdstat_set_flags: notImplemented("fd_fdstat_set_flags"),
    fd_readdir,
  };

  return imports;
}

// ---------------------------------------------------------------------------
// flushWorkFileFds
// ---------------------------------------------------------------------------

/**
 * Flush all dirty work-file entries in `fdTable` to Tauri via `invokeFn`.
 *
 * Called by the spawn handler after a foreground child exits to persist any
 * buffered writes that accumulated through childFds.write() during stdout
 * routing (the buffered-redirect-not-flushed bug fix, T7).
 *
 * "Fail fast, fail clear": flush failures are logged with the path so they
 * appear in logcat; the error is re-thrown so the caller can surface it in
 * stderr. The flush does NOT abort silently.
 */
export async function flushWorkFileFds(
  fdTable: import("./wasi-process-table").FdTable,
  invokeFn: InvokeFn,
): Promise<void> {
  for (const [_fd, entry] of fdTable.entries()) {
    if (
      entry.kind === "work-file" &&
      entry.dirty === true &&
      entry.cachedContents !== undefined
    ) {
      const content = new TextDecoder().decode(entry.cachedContents);
      try {
        await invokeFn("fs_write_file", { path: toTauriPath(entry.path), content });
        entry.dirty = false;
      } catch (err) {
        console.error(
          `[wasi-fs-tauri] flushWorkFileFds: failed to flush "${entry.path}": ${String(err)}`,
        );
        throw err;
      }
    }
  }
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
  // T6: MemFS-tier syscalls — wired so JSPI can bridge async dispatch.
  "path_open",
  "fd_close",
  "fd_read",
  "fd_write",
  "fd_seek",
  "fd_readdir",
  "path_create_directory",
  "fd_filestat_get",
  "path_filestat_get",
  "path_unlink_file",
  "path_remove_directory",
  // T7: work-file flush syscalls — async because they call Tauri fs_write_file.
  "fd_sync",
  "fd_datasync",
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
