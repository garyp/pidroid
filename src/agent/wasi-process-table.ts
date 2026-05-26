// src/agent/wasi-process-table.ts
//
// ProcessState for Phase 3c: cwd, env, pid, and the fd table.
//
// Contract: tool-worker/entry.ts must call setProcessState() before any
// extended syscall is dispatched; getProcessState() throws if it hasn't.

import { MemFsRoot, type MemFsFile } from "./wasi-fs-memfs";

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/**
 * Maximum CWD length in bytes. Matches POSIX PATH_MAX in spirit.
 * normalizePath() rejects results that exceed this.
 */
export const MAX_CWD_LEN = 4096;

// ---------------------------------------------------------------------------
// WASI errno constants re-exported for external callers
// ---------------------------------------------------------------------------

/** WASI errno: invalid seek on a stream/pipe */
export const ERRNO_SPIPE = 70;

// ---------------------------------------------------------------------------
// Seek whence constants (matching WASI spec)
// ---------------------------------------------------------------------------

/** Seek from start of file */
export const SEEK_SET = 0;
/** Seek relative to current position */
export const SEEK_CUR = 1;
/** Seek from end of file */
export const SEEK_END = 2;

// ---------------------------------------------------------------------------
// FdEntry discriminated union
// ---------------------------------------------------------------------------

export type FdEntry =
  | { kind: "stdin"; chunks: Uint8Array[]; eof: boolean }
  | { kind: "stdout"; postMessage: (chunk: Uint8Array) => void }
  | { kind: "stderr"; postMessage: (chunk: Uint8Array) => void }
  | { kind: "memfs-file"; node: MemFsFile; offset: number }
  | {
      kind: "work-file";
      path: string;
      offset: number;
      /** Cached file contents loaded on first read (T7). Undefined until first read/write. */
      cachedContents?: Uint8Array;
      /** True when cachedContents has been modified and must be flushed to Tauri on close/sync. */
      dirty?: boolean;
      /**
       * True when this fd was opened with REDIRECT_APPEND.
       * spawnViaPort pre-loads existing file content into cachedContents and
       * sets offset to cachedContents.length before sending the run message
       * to the child worker, so subsequent writes append correctly.
       */
      appendMode?: boolean;
    } // Tauri-backed (T7)
  | { kind: "pipe"; tmpfile: string } // wash file-based pipe simulation
  | { kind: "preopen-dir"; vpath: string } // virtual root entries (/tmp, /work, /)
  | { kind: "virtual-binary"; argv0: string }; // virtual coreutils path (T5 path_open)

// ---------------------------------------------------------------------------
// FdTable
// ---------------------------------------------------------------------------

/**
 * Per-process file-descriptor table.
 *
 * Integer fd → FdEntry. Closed fds are absent from the map.
 *
 * "Fail fast, fail clear" contract:
 * - Accessing a closed fd throws an error containing "EBADF".
 * - Reading from a write-only fd (stdout/stderr) throws.
 * - Writing to a read-only fd (stdin) throws.
 * - Seeking on a stream fd (stdin/stdout/stderr/pipe) returns ERRNO_SPIPE (70).
 */
export class FdTable {
  /** The raw fd → entry map. Use _setRaw for populating during construction. */
  readonly _table: Map<number, FdEntry> = new Map();
  private _nextFd: number = 6; // fds 0-5 reserved for initial assignments

  /** The in-memory /tmp filesystem. Shared by all memfs-file fds in this table. */
  _memfsRoot: MemFsRoot = new MemFsRoot();

  // -------------------------------------------------------------------------
  // Internal raw setter (used by createInitialFdTable + clone)
  // -------------------------------------------------------------------------

  /**
   * Set an fd entry directly, bypassing the _nextFd counter.
   * Only for use by createInitialFdTable and clone().
   */
  _setRaw(fd: number, entry: FdEntry): void {
    this._table.set(fd, entry);
    if (fd >= this._nextFd) {
      this._nextFd = fd + 1;
    }
  }

  // -------------------------------------------------------------------------
  // Internal get helper
  // -------------------------------------------------------------------------

  private _get(fd: number): FdEntry {
    const entry = this._table.get(fd);
    if (entry === undefined) {
      throw new Error(`[fd-table] EBADF: fd ${fd} is not open`);
    }
    return entry;
  }

  // -------------------------------------------------------------------------
  // has
  // -------------------------------------------------------------------------

  /** Return true if `fd` is currently open. */
  has(fd: number): boolean {
    return this._table.has(fd);
  }

  // -------------------------------------------------------------------------
  // getEntry
  // -------------------------------------------------------------------------

  /**
   * Return the raw FdEntry for `fd`, or `undefined` if not open.
   * Used by WASI syscall impls (T6+) that inspect the entry kind before routing.
   */
  getEntry(fd: number): FdEntry | undefined {
    return this._table.get(fd);
  }

  // -------------------------------------------------------------------------
  // memfsRoot
  // -------------------------------------------------------------------------

  /** Return the MemFS root for this process. */
  get memfsRoot(): MemFsRoot {
    return this._memfsRoot;
  }

  // -------------------------------------------------------------------------
  // open
  // -------------------------------------------------------------------------

  /**
   * Open a path and return a new fd.
   *
   * Path routing:
   * - "/tmp/..." paths → memfs-file backed by this table's MemFsRoot.
   * - All other absolute paths → work-file (Tauri-backed, actual I/O in T7).
   *
   * `oflags` is reserved for future use (T6 wires WASI oflags bits).
   * For T3: opens create-or-reuse a memfs node; work-file fds are allocated
   * but reads/writes return a NOTSUP error until T7.
   */
  open(absPath: string, _oflags: number = 0): number {
    const fd = this._nextFd++;

    if (absPath === "/tmp" || absPath.startsWith("/tmp/")) {
      // MemFS-backed
      let node = this._memfsRoot.resolve(absPath);
      if (node === undefined) {
        node = this._memfsRoot.create(absPath, "file");
      }
      if (node.kind !== "file") {
        throw new Error(`[fd-table] open: "${absPath}" is a directory, not a file`);
      }
      this._table.set(fd, { kind: "memfs-file", node, offset: 0 });
    } else {
      // Work-file (Tauri-backed — actual I/O implemented in T7)
      this._table.set(fd, { kind: "work-file", path: absPath, offset: 0 });
    }

    return fd;
  }

  // -------------------------------------------------------------------------
  // openVirtualBinary
  // -------------------------------------------------------------------------

  /**
   * Allocate a new fd for a virtual coreutils binary path.
   *
   * The fd has kind "virtual-binary" with `argv0` set to the command name.
   * Reads/writes on this fd are not meaningful — it exists only so wash can
   * call path_open → fd_filestat_get → fd_close on the path before spawn,
   * without hitting ENOTSUP and aborting the lookup.
   */
  openVirtualBinary(argv0: string): number {
    const fd = this._nextFd++;
    this._table.set(fd, { kind: "virtual-binary", argv0 });
    return fd;
  }

  // -------------------------------------------------------------------------
  // close
  // -------------------------------------------------------------------------

  /**
   * Close `fd`. Throws EBADF if `fd` is not open.
   */
  close(fd: number): void {
    if (!this._table.has(fd)) {
      throw new Error(`[fd-table] EBADF: close on fd ${fd} which is not open`);
    }
    this._table.delete(fd);
  }

  // -------------------------------------------------------------------------
  // read
  // -------------------------------------------------------------------------

  /**
   * Read up to `len` bytes from `fd`.
   *
   * Returns the bytes read, or the string `"EOF"` when no more data is available.
   *
   * Supported kinds for T3: stdin, memfs-file.
   * work-file: throws NOTSUP (implemented in T7).
   * stdout/stderr/preopen-dir/pipe: throws with a clear error.
   */
  read(fd: number, len: number): Uint8Array | "EOF" {
    const entry = this._get(fd);

    switch (entry.kind) {
      case "stdin": {
        if (entry.chunks.length === 0) {
          return entry.eof ? "EOF" : new Uint8Array(0);
        }
        // Drain chunks up to `len` bytes.
        const output: Uint8Array[] = [];
        let remaining = len;
        while (entry.chunks.length > 0 && remaining > 0) {
          const chunk = entry.chunks[0]!;
          if (chunk.length <= remaining) {
            output.push(chunk);
            remaining -= chunk.length;
            entry.chunks.shift();
          } else {
            // Partial read from first chunk — leave the remainder in place.
            output.push(chunk.subarray(0, remaining));
            entry.chunks[0] = chunk.subarray(remaining);
            remaining = 0;
          }
        }
        if (output.length === 0) {
          return entry.eof ? "EOF" : new Uint8Array(0);
        }
        // Concatenate into a single buffer.
        const totalBytes = output.reduce((acc, c) => acc + c.length, 0);
        const result = new Uint8Array(totalBytes);
        let offset = 0;
        for (const c of output) {
          result.set(c, offset);
          offset += c.length;
        }
        return result;
      }

      case "memfs-file": {
        const { node } = entry;
        if (entry.offset >= node.contents.length) {
          return "EOF";
        }
        const slice = node.contents.subarray(entry.offset, entry.offset + len);
        entry.offset += slice.length;
        return slice.slice(); // Return a copy so the caller owns it.
      }

      case "work-file": {
        // T7 will implement Tauri-backed reads. Fail clearly for now.
        throw new Error(
          `[fd-table] ENOTSUP: read from work-file fd ${fd} (path: ${entry.path}) not yet implemented (T7)`,
        );
      }

      case "stdout":
      case "stderr":
        throw new Error(`[fd-table] EBADF: cannot read from ${entry.kind} fd ${fd}`);

      case "preopen-dir":
        throw new Error(`[fd-table] EISDIR: cannot read from preopen-dir fd ${fd} (vpath: ${entry.vpath})`);

      case "pipe":
        throw new Error(`[fd-table] ENOTSUP: pipe fd ${fd} reads not yet implemented (T6)`);

      case "virtual-binary":
        throw new Error(`[fd-table] EBADF: cannot read from virtual-binary fd ${fd} (argv0: ${entry.argv0})`);
    }
  }

  // -------------------------------------------------------------------------
  // write
  // -------------------------------------------------------------------------

  /**
   * Write `bytes` to `fd`. Returns the number of bytes written.
   *
   * Supported kinds for T3: stdout, stderr, memfs-file.
   * work-file: throws NOTSUP (implemented in T7).
   * stdin/preopen-dir/pipe: throws with a clear error.
   */
  write(fd: number, bytes: Uint8Array): number {
    const entry = this._get(fd);

    switch (entry.kind) {
      case "stdout": {
        entry.postMessage(bytes.slice());
        return bytes.length;
      }

      case "stderr": {
        entry.postMessage(bytes.slice());
        return bytes.length;
      }

      case "memfs-file": {
        const { node } = entry;
        const end = entry.offset + bytes.length;
        if (end > node.contents.length) {
          // Grow the buffer to accommodate the write.
          const grown = new Uint8Array(end);
          grown.set(node.contents);
          node.contents = grown;
        }
        node.contents.set(bytes, entry.offset);
        node.mtimeMs = Date.now();
        entry.offset = end;
        return bytes.length;
      }

      case "work-file": {
        // Buffer the write into cachedContents so spawn-redirect targets
        // accumulate the child's output before the flush on done (T7 fix).
        if (entry.cachedContents === undefined) {
          entry.cachedContents = new Uint8Array(0);
        }
        const end = entry.offset + bytes.length;
        if (end > entry.cachedContents.length) {
          const grown = new Uint8Array(end);
          grown.set(entry.cachedContents);
          entry.cachedContents = grown;
        }
        entry.cachedContents.set(bytes, entry.offset);
        entry.offset = end;
        entry.dirty = true;
        return bytes.length;
      }

      case "stdin":
        throw new Error(`[fd-table] EBADF: cannot write to stdin fd ${fd}`);

      case "preopen-dir":
        throw new Error(`[fd-table] EISDIR: cannot write to preopen-dir fd ${fd} (vpath: ${entry.vpath})`);

      case "pipe":
        throw new Error(`[fd-table] ENOTSUP: pipe fd ${fd} writes not yet implemented (T6)`);

      case "virtual-binary":
        throw new Error(`[fd-table] EBADF: cannot write to virtual-binary fd ${fd} (argv0: ${entry.argv0})`);
    }
  }

  // -------------------------------------------------------------------------
  // seek
  // -------------------------------------------------------------------------

  /**
   * Seek `fd` to a new position. Returns the new absolute byte offset.
   *
   * For stream fds (stdin/stdout/stderr/pipe) returns ERRNO_SPIPE (70)
   * as the WASI spec requires — this is NOT a throw, it's a valid return.
   *
   * `whence`: SEEK_SET=0, SEEK_CUR=1, SEEK_END=2
   */
  seek(fd: number, offset: number, whence: number): number {
    const entry = this._get(fd);

    switch (entry.kind) {
      case "stdin":
      case "stdout":
      case "stderr":
      case "pipe":
        return ERRNO_SPIPE;

      case "memfs-file": {
        const size = entry.node.contents.length;
        let newOffset: number;
        if (whence === SEEK_SET) {
          newOffset = offset;
        } else if (whence === SEEK_CUR) {
          newOffset = entry.offset + offset;
        } else if (whence === SEEK_END) {
          newOffset = size + offset;
        } else {
          throw new Error(`[fd-table] seek: unknown whence ${whence} on fd ${fd}`);
        }
        if (newOffset < 0) {
          throw new Error(`[fd-table] seek: resulting offset ${newOffset} is negative (fd ${fd})`);
        }
        entry.offset = newOffset;
        return newOffset;
      }

      case "work-file": {
        // T7: use cachedContents length for SEEK_END if contents are loaded.
        let newOffset: number;
        if (whence === SEEK_SET) {
          newOffset = offset;
        } else if (whence === SEEK_CUR) {
          newOffset = entry.offset + offset;
        } else if (whence === SEEK_END) {
          // If contents are cached (post-read), use their length as file size.
          // Otherwise fall back to treating offset as absolute (best-effort).
          const fileSize = entry.cachedContents?.length ?? 0;
          newOffset = fileSize + offset;
        } else {
          throw new Error(`[fd-table] seek: unknown whence ${whence} on fd ${fd}`);
        }
        if (newOffset < 0) {
          throw new Error(`[fd-table] seek: resulting offset ${newOffset} is negative (fd ${fd})`);
        }
        entry.offset = newOffset;
        return newOffset;
      }

      case "preopen-dir":
        throw new Error(`[fd-table] EISDIR: cannot seek on preopen-dir fd ${fd} (vpath: ${entry.vpath})`);

      case "virtual-binary":
        throw new Error(`[fd-table] EBADF: cannot seek on virtual-binary fd ${fd} (argv0: ${entry.argv0})`);
    }
  }

  // -------------------------------------------------------------------------
  // dup
  // -------------------------------------------------------------------------

  /**
   * Copy the FdEntry from `srcFd` into `dstFd`.
   *
   * Both fds point to the SAME backing object (shallow copy, NOT deep-copied)
   * — matching POSIX dup2 semantics. A write through dstFd is visible via srcFd.
   *
   * If `dstFd` is already open it is closed silently (like dup2).
   * Throws EBADF if `srcFd` is not open.
   */
  dup(srcFd: number, dstFd: number): void {
    const entry = this._get(srcFd); // throws EBADF if srcFd not open
    this._table.delete(dstFd); // close dstFd if open (silent, like dup2)
    this._table.set(dstFd, entry);
    if (dstFd >= this._nextFd) {
      this._nextFd = dstFd + 1;
    }
  }

  // -------------------------------------------------------------------------
  // clone
  // -------------------------------------------------------------------------

  /**
   * Produce an independent FdTable for subprocess spawn.
   *
   * The clone gets a new Map, but FdEntry objects (and their backing nodes,
   * such as MemFsFile) are SHARED by reference:
   * - stdout/stderr sinks are shared so the child's output flows to the
   *   parent's postMessage callbacks.
   * - MemFS nodes are shared so the child can see /tmp files the parent created.
   *
   * Offsets within file-like entries are shallow-copied by value (spread),
   * so each fd in the clone has its own independent seek position from birth.
   */
  clone(): FdTable {
    const copy = new FdTable();
    copy._memfsRoot = this._memfsRoot; // same MemFS tree
    copy._nextFd = this._nextFd;
    for (const [fd, entry] of this._table) {
      // Spread to give each entry an independent offset field, while still
      // sharing the underlying node reference (file contents, postMessage fn).
      copy._table.set(fd, { ...entry } as FdEntry);
    }
    return copy;
  }

  // -------------------------------------------------------------------------
  // allocateFd / entries
  // -------------------------------------------------------------------------

  /**
   * Allocate the next available fd number, insert `entry`, and return the fd.
   *
   * Replaces the pattern `fdTable["_nextFd"]++ + fdTable["_table"].set(fd, entry)`
   * that was scattered across wasi-fs-tauri.ts.
   */
  allocateFd(entry: FdEntry): number {
    const fd = this._nextFd++;
    this._table.set(fd, entry);
    return fd;
  }

  /**
   * Iterate over all open fds and their entries.
   * Used by flushWorkFileFds (wasi-fs-tauri.ts) without exposing _table directly.
   */
  entries(): IterableIterator<[number, FdEntry]> {
    return this._table.entries();
  }

  // -------------------------------------------------------------------------
  // setStdoutPostMessage / setStderrPostMessage
  // -------------------------------------------------------------------------

  /**
   * Replace the postMessage callback on the stdout fd (fd 1).
   * Called by entry.ts to wire the real postMessage sink after construction.
   * Throws if fd 1 is not a "stdout" entry.
   */
  setStdoutPostMessage(fn: (chunk: Uint8Array) => void): void {
    const entry = this._get(1);
    if (entry.kind !== "stdout") {
      throw new Error("[fd-table] setStdoutPostMessage: fd 1 is not a stdout entry");
    }
    entry.postMessage = fn;
  }

  /**
   * Replace the postMessage callback on the stderr fd (fd 2).
   * Called by entry.ts to wire the real postMessage sink after construction.
   * Throws if fd 2 is not a "stderr" entry.
   */
  setStderrPostMessage(fn: (chunk: Uint8Array) => void): void {
    const entry = this._get(2);
    if (entry.kind !== "stderr") {
      throw new Error("[fd-table] setStderrPostMessage: fd 2 is not a stderr entry");
    }
    entry.postMessage = fn;
  }
}

// ---------------------------------------------------------------------------
// createInitialFdTable
// ---------------------------------------------------------------------------

export interface InitialFdTableOpts {
  /** Initial bytes for stdin. If omitted, stdin starts empty with eof=true. */
  stdin?: Uint8Array;
  /** postMessage callback for stdout writes. */
  stdoutPostMessage: (chunk: Uint8Array) => void;
  /** postMessage callback for stderr writes. */
  stderrPostMessage: (chunk: Uint8Array) => void;
}

/**
 * Create an FdTable pre-populated with the standard 6 fds:
 *
 *   fd 0 = stdin        (chunks from `opts.stdin`, or empty + eof=true)
 *   fd 1 = stdout       (routes to `opts.stdoutPostMessage`)
 *   fd 2 = stderr       (routes to `opts.stderrPostMessage`)
 *   fd 3 = preopen-dir "/"      (sentinel for path_readlink extended syscalls)
 *   fd 4 = preopen-dir "/tmp"   (MemFS-backed)
 *   fd 5 = preopen-dir "/"      (Tauri-backed sandbox root; routing is preopen-driven via the preopens map)
 */
export function createInitialFdTable(opts: InitialFdTableOpts): FdTable {
  const table = new FdTable();

  const stdinChunks: Uint8Array[] = opts.stdin ? [opts.stdin] : [];

  table._setRaw(0, { kind: "stdin", chunks: stdinChunks, eof: true });
  table._setRaw(1, { kind: "stdout", postMessage: opts.stdoutPostMessage });
  table._setRaw(2, { kind: "stderr", postMessage: opts.stderrPostMessage });
  table._setRaw(3, { kind: "preopen-dir", vpath: "/" });
  table._setRaw(4, { kind: "preopen-dir", vpath: "/tmp" });
  table._setRaw(5, { kind: "preopen-dir", vpath: "/" });

  return table;
}

// ---------------------------------------------------------------------------
// ProcessState
// ---------------------------------------------------------------------------

export interface ProcessState {
  pid: number;
  cwd: string;
  env: Map<string, string>;
  fdTable: FdTable;
}

// ---------------------------------------------------------------------------
// Path normalization
// ---------------------------------------------------------------------------

/**
 * Resolve `path` against `cwd` and return a normalized absolute POSIX path.
 *
 * Rules:
 * - An absolute `path` (starts with "/") is resolved from root, ignoring cwd.
 * - A relative `path` is resolved against `cwd`.
 * - `.` segments are discarded.
 * - `..` segments pop the last component (clamped at root — no escape above "/").
 * - Trailing slashes are stripped (except bare "/").
 * - An empty `path` is treated as "." (returns cwd unchanged).
 * - Throws if the resulting path exceeds MAX_CWD_LEN bytes.
 */
export function normalizePath(cwd: string, path: string): string {
  if (path === "") {
    path = ".";
  }

  // Choose the base: absolute paths start from root, relative from cwd.
  const base = path.startsWith("/") ? "/" : cwd;

  // Split into components, filtering empty strings from leading/trailing/double slashes.
  const baseComponents = base === "/" ? [] : base.slice(1).split("/").filter(Boolean);
  const pathComponents = path.split("/").filter(Boolean);

  const parts: string[] = [...baseComponents];
  for (const component of pathComponents) {
    if (component === ".") {
      // No-op.
    } else if (component === "..") {
      if (parts.length > 0) {
        parts.pop();
      }
      // If already at root, stay at root (no escape above "/").
    } else {
      parts.push(component);
    }
  }

  const result = "/" + parts.join("/");

  if (new TextEncoder().encode(result).length > MAX_CWD_LEN) {
    throw new Error(
      `[wasi-process-table] path exceeds MAX_CWD_LEN (${MAX_CWD_LEN}): ${result.slice(0, 64)}…`,
    );
  }

  return result;
}

// ---------------------------------------------------------------------------
// setCwd
// ---------------------------------------------------------------------------

/**
 * Validate `newCwd` and assign it to `state.cwd`.
 *
 * Throws if the path is empty or exceeds MAX_CWD_LEN bytes.
 * The caller (chdir handler) is responsible for normalizing the path first.
 */
export function setCwd(state: ProcessState, newCwd: string): void {
  if (!newCwd) {
    throw new Error("[wasi-process-table] setCwd: empty path");
  }
  const byteLen = new TextEncoder().encode(newCwd).length;
  if (byteLen > MAX_CWD_LEN) {
    throw new Error(
      `[wasi-process-table] setCwd: path exceeds MAX_CWD_LEN (${MAX_CWD_LEN}): ${newCwd.slice(0, 64)}…`,
    );
  }
  state.cwd = newCwd;
}

// ---------------------------------------------------------------------------
// Module-level singleton (set by tool-worker/entry.ts before any syscall)
// ---------------------------------------------------------------------------

let _processState: ProcessState | null = null;

export function setProcessState(state: ProcessState): void {
  _processState = state;
}

export function getProcessState(): ProcessState {
  if (!_processState) {
    throw new Error(
      "ProcessState not initialized — tool-worker entry must call setProcessState before any extended syscall",
    );
  }
  return _processState;
}
