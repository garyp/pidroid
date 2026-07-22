// src/agent/fs-drivers/opfs.ts
//
// OpfsDriver — JS sync driver backed by OPFS.  Owns the OPFS-backed sync
// filesystem state (sync-handle pool, shadow tree, deferred-write buffer)
// and exposes it via the `JsFsDriverSync` interface plus OPFS-specific
// extras (appendFileSync, rmSync, realpathSyncOf, openSync/readSync/closeSync).
//
// Constructed at worker boot with the mount prefix it is responsible for
// (e.g. "/home/user/.pi").  All rel-paths supplied to its methods are joined
// with `basePathParts` to compute the absolute OPFS path-parts used by the
// sync-handle pool keys.
//
// Plan B Task 3.2 inverted the delegation: previously OpfsDriver was a thin
// wrapper around the public API in `src/stubs/node-fs.ts`; now OpfsDriver is
// the source of truth and `node-fs.ts` is a layer-1 dispatcher that calls
// the registered driver.  The OPFS state (shadow tree, deferred-write
// buffer, initOPFSStub, populateShadow) lives in `opfs-state.ts`.

import { Buffer } from "buffer";
import {
  getCachedSyncHandle,
  evictHandle,
  evictHandlesUnder,
  resolveDir,
  primeSyncHandle as _primeSyncHandle,
} from "../opfs-fs-root";
import {
  deferredWrites,
  shadowEnsureDir,
  shadowLookup,
  shadowRemove,
  shadowSetFile,
} from "./opfs-state";
import type { JsFsDriverSync } from "../mount/js-driver";
import type { Capabilities, DirEntry, FileStats, FsCallContext } from "../mount/types";

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

// Canary marker for a "handle not primed" miss. Emitted (via console.error)
// alongside the throw at every unprimed sync-read/write site, so a miss is
// visible in logs/logcat even when a caller SWALLOWS the throw. That is not
// hypothetical: upstream `SessionManager.readSessionHeader()` wraps its read in
// try/catch and returns null on a miss, which is exactly how the boot-walk
// priming separation silently dropped session resume (a swallowed miss, not a
// crash). Android/e2e tests assert this marker is absent across a normal
// boot/resume cycle — a swallowed regression trips the canary even though the
// behaviour degrades quietly. Keep this string in sync with any test that
// greps for it (tests/android/session-resume.spec.ts).
export const OPFS_NOT_PRIMED_MARKER = "[pidroid] OPFS handle-not-primed miss";

/**
 * Emit the not-primed canary and return the message to throw. A miss NEVER
 * happens in correct operation — every read of a prior-session file must be
 * preceded by primeSyncHandle() (see AGENTS.md "OPFS sync-handle priming" and
 * docs/superpowers/specs/2026-07-21-opfs-handle-priming-separation-design.md).
 */
function notPrimed(syscall: string, key: string): string {
  const msg = `${syscall}: OPFS handle not primed for "${key}" — call primeSyncHandle() first`;
  // Loud even if the throw below is caught: the canary is the whole point.
  console.error(`${OPFS_NOT_PRIMED_MARKER}: ${syscall} "${key}"`);
  return msg;
}

/** Split an absolute path into path-parts, skipping leading "/" and empties. */
function splitPath(p: string): string[] {
  let s = p;
  if (s.startsWith("/")) s = s.slice(1);
  return s.split("/").filter((part) => part.length > 0);
}

function enoent(syscall: string, path: string): NodeJS.ErrnoException {
  const err = new Error(
    `ENOENT: no such file or directory, ${syscall} '${path}'`,
  ) as NodeJS.ErrnoException;
  err.code = "ENOENT";
  err.errno = -2;
  err.syscall = syscall;
  err.path = path;
  return err;
}

// Synthetic responses for paths we don't model. pi-coding-agent's config.js
// has a TOP-LEVEL (no try/catch) `readFileSync(getPackageJsonPath(), "utf-8")`
// at module load time, so any path ending in /package.json must return
// SOMETHING parseable or the whole worker fails to boot.
const SYNTHETIC_PACKAGE_JSON = JSON.stringify({
  name: "@earendil-works/pi-coding-agent",
  version: "0.74.0",
  piConfig: { name: "pi", configDir: ".pi" },
});

type ReadFileOptions =
  | string
  | { encoding?: string; flag?: string }
  | null
  | undefined;

// ---------------------------------------------------------------------------
// File-descriptor table — single global table shared across driver instances.
//
// Stored on globalThis like the other OPFS state so Vite's pre-bundled copies
// see the same fd table.  fds are integers >= 100.
// ---------------------------------------------------------------------------

type FdEntry = { parts: string[]; pos: number; openedForWrite: boolean };
const _FD_TABLE_KEY = "__pidroid_opfs_fd_table__";
const _FD_COUNTER_KEY = "__pidroid_opfs_fd_counter__";
type GlobalWithFd = typeof globalThis & {
  [_FD_TABLE_KEY]?: Map<number, FdEntry>;
  [_FD_COUNTER_KEY]?: { next: number };
};
if (!(globalThis as GlobalWithFd)[_FD_TABLE_KEY]) {
  (globalThis as GlobalWithFd)[_FD_TABLE_KEY] = new Map();
}
if (!(globalThis as GlobalWithFd)[_FD_COUNTER_KEY]) {
  (globalThis as GlobalWithFd)[_FD_COUNTER_KEY] = { next: 100 };
}
const fdTable = (globalThis as GlobalWithFd)[_FD_TABLE_KEY] as Map<number, FdEntry>;
const fdCounter = (globalThis as GlobalWithFd)[_FD_COUNTER_KEY] as { next: number };

// ---------------------------------------------------------------------------
// OpfsDriver
// ---------------------------------------------------------------------------

export class OpfsDriver implements JsFsDriverSync {
  readonly kind = "js:opfs";
  readonly capabilities: Capabilities = { readable: true, writable: true };

  /** OPFS path-parts derived from the mount prefix. E.g. "/home/user/.pi"
   *  → ["home", "user", ".pi"]. All rel-path calls are joined with this base. */
  private readonly basePathParts: string[];
  private readonly mountPrefix: string;

  constructor(mountPrefix: string) {
    if (!mountPrefix.startsWith("/")) {
      throw new Error(`OpfsDriver: mountPrefix must be absolute (got: ${mountPrefix})`);
    }
    const trimmed = mountPrefix.replace(/\/+$/, "");
    this.mountPrefix = trimmed === "" ? "/" : trimmed;
    this.basePathParts = splitPath(this.mountPrefix);
  }

  /** Join the driver's mount prefix with a rel-path, producing OPFS path-parts. */
  private pathParts(rel: string): string[] {
    return [...this.basePathParts, ...splitPath(rel)];
  }

  /** Absolute OPFS path-parts for `rel` (public: used by AsyncOpfsDriver + priming). */
  absoluteParts(rel: string): string[] {
    return this.pathParts(rel);
  }

  /** Absolute path string (used for error messages). */
  private fullPath(rel: string): string {
    if (this.mountPrefix === "/") return rel === "" ? "/" : `/${splitPath(rel).join("/")}`;
    if (rel === "") return this.mountPrefix;
    return `${this.mountPrefix}/${splitPath(rel).join("/")}`;
  }

  // ----- JsFsDriverSync (7 standard methods) -----

  readFileSync(rel: string, _ctx: FsCallContext): Uint8Array {
    return this.readFileSyncRaw(rel) as Uint8Array;
  }

  writeFileSync(rel: string, content: Uint8Array, _ctx: FsCallContext): void {
    this.writeFileSyncRaw(rel, content);
  }

  existsSync(rel: string, _ctx: FsCallContext): boolean {
    return shadowLookup(this.pathParts(rel)) !== undefined;
  }

  statSync(rel: string, _ctx: FsCallContext): FileStats {
    const parts = this.pathParts(rel);
    const node = shadowLookup(parts);
    if (!node) throw new Error(`ENOENT: no such file or directory, stat '${this.fullPath(rel)}'`);
    return {
      is_file: node.kind === "file",
      is_dir: node.kind === "dir",
      size: node.kind === "file" ? node.size : 0,
      modified_ms: node.mtimeMs,
    };
  }

  readdirSync(rel: string, _ctx: FsCallContext): DirEntry[] {
    const parts = this.pathParts(rel);
    const node = shadowLookup(parts);
    if (!node || node.kind !== "dir") {
      throw new Error(`ENOENT: no such file or directory, scandir '${this.fullPath(rel)}'`);
    }
    return Array.from(node.children.entries()).map(([name, child]) => ({
      name,
      is_file: child.kind === "file",
      is_dir: child.kind === "dir",
      size: child.kind === "file" ? child.size : 0,
    }));
  }

  mkdirSync(rel: string, _ctx: FsCallContext): void {
    // Layer-2/3 contract: mkdirSync creates the directory and any missing
    // parents (matches the Operations interface expected behavior).
    this.mkdirSyncRaw(rel, { recursive: true });
  }

  unlinkSync(rel: string, _ctx: FsCallContext): void {
    this.unlinkSyncRaw(rel);
  }

  // ----- OPFS-specific extras (not part of JsFsDriverSync) -----

  /**
   * Append `content` to the file at `rel`.  Used by SessionManager's append-only
   * JSONL writes.  Buffers if the OPFS handle isn't yet primed.
   */
  appendFileSync(rel: string, content: Uint8Array | string): void {
    const parts = this.pathParts(rel);
    const handle = getCachedSyncHandle(parts);
    const buf =
      typeof content === "string" ? new TextEncoder().encode(content) : new Uint8Array(content);
    if (!handle) {
      // Sync handle not yet primed. Buffer the append so it can be replayed
      // by drainWriteBuffer() after the handle is primed asynchronously.
      const key = parts.join("/");
      deferredWrites.push({ mode: "append", key, parts, data: buf });
      // Update shadow size: sum existing shadow size + new bytes.
      const existing = shadowLookup(parts);
      const existingSize = existing?.kind === "file" ? existing.size : 0;
      shadowSetFile(parts, existingSize + buf.byteLength);
      return;
    }
    const offset = handle.getSize();
    const written = handle.write(buf, { at: offset });
    if (written !== buf.byteLength) {
      throw new Error(
        `appendFileSync: short write for "${this.fullPath(rel)}" (${written}/${buf.byteLength} bytes)`,
      );
    }
    handle.flush();
    shadowSetFile(parts, offset + written);
  }

  /** Remove a file or (with `recursive: true`) a directory subtree. */
  rmSync(rel: string, opts?: { recursive?: boolean; force?: boolean }): void {
    if (opts?.recursive) {
      const parts = this.pathParts(rel);
      // Evict any pooled sync handles for files inside this subtree before
      // tearing down OPFS and shadow.
      try { evictHandlesUnder(parts.join("/")); } catch { /* best-effort */ }
      shadowRemove(parts);
      void (async () => {
        if (parts.length === 0) return;
        try {
          const dir = await resolveDir(parts.slice(0, -1));
          await dir.removeEntry(parts[parts.length - 1]!, { recursive: true });
        } catch {
          // Best-effort — ignore errors.
        }
      })();
    } else {
      this.unlinkSyncRaw(rel);
    }
  }

  /** Identity realpath (OPFS has no symlinks); echoes the joined absolute path. */
  realpathSyncOf(rel: string): string {
    return this.fullPath(rel);
  }

  /**
   * Allocate an fd referencing `rel`; pair with `readSync` / `writeSync` /
   * `closeSync`.
   *
   * Write-mode flags ("w"/"wx", matching Node's fs open-flag strings) truncate
   * the file immediately, mirroring Node's O_TRUNC semantics — pi-coding-agent's
   * SessionManager._rewriteFile()/_persist() open with "w"/"wx" and then loop
   * `writeFileSync(fd, line)` to atomically rewrite the whole file, relying on
   * the initial open to have cleared any prior (longer) content.
   *
   * If the handle isn't primed yet (e.g. createBranchedSession() writing a
   * brand-new fork target file synchronously, before pi-rpc-server.ts gets a
   * chance to prime it — see the "clone"/"fork" cases), truncation is
   * represented as an empty deferred "write" op instead of touching real
   * storage. writeSync() below appends each subsequent chunk to that same
   * deferred entry, and drainWriteBuffer() (opfs-state.ts) replays the whole
   * sequence once the handle is primed. This mirrors the fallback
   * writeFileSyncRaw()/appendFileSync() already have for the path-based sync
   * write API — the fd-based pair just never had it.
   */
  openSync(rel: string, flags: string | number, _mode?: number): number {
    const parts = this.pathParts(rel);
    const fd = fdCounter.next++;
    const openedForWrite = typeof flags === "string" && flags.includes("w");
    fdTable.set(fd, { parts, pos: 0, openedForWrite });
    if (openedForWrite) {
      const handle = getCachedSyncHandle(parts);
      if (handle) {
        handle.truncate(0);
        handle.flush();
      } else {
        const key = parts.join("/");
        const start = deferredWrites.findIndex((op) => op.key === key);
        if (start !== -1) {
          let end = start;
          while (end < deferredWrites.length && deferredWrites[end]!.key === key) end++;
          deferredWrites.splice(start, end - start);
        }
        deferredWrites.push({ mode: "write", key, parts, data: new Uint8Array(0) });
        shadowSetFile(parts, 0);
      }
    }
    return fd;
  }

  /** Read into `buffer` at `offset` for `length` bytes from `position`. */
  readSync(
    fd: number,
    buffer: Uint8Array,
    offset: number,
    length: number,
    position: number | null,
  ): number {
    const entry = fdTable.get(fd);
    if (!entry) throw new Error(`readSync: invalid fd ${fd}`);
    const handle = getCachedSyncHandle(entry.parts);
    if (!handle) {
      throw new Error(notPrimed("readSync", entry.parts.join("/")));
    }
    const readAt = position !== null ? position : entry.pos;
    const size = handle.getSize();
    const actualLength = Math.min(length, Math.max(0, size - readAt));
    if (actualLength <= 0) return 0;
    const tmp = new Uint8Array(actualLength);
    const bytesRead = handle.read(tmp, { at: readAt });
    (buffer as Uint8Array).set(tmp.subarray(0, bytesRead), offset);
    if (position === null) entry.pos = readAt + bytesRead;
    return bytesRead;
  }

  /**
   * Write `data` to the fd's current position and advance it, mirroring
   * Node's `fs.writeFileSync(fd, data)` / `fs.writeSync(fd, data)` overload.
   * Required by pi-coding-agent 0.80.10's SessionManager._rewriteFile()/
   * _persist(), which open a session file with "w"/"wx" and loop
   * `writeFileSync(fd, line)` per entry to atomically rewrite the file —
   * upstream 0.75.4 did not exercise this fd-based write path.
   *
   * If the handle isn't primed yet and this fd was opened with "w"/"wx",
   * buffer the chunk as a deferred "append" onto the truncating "write" op
   * openSync() already queued — see openSync()'s doc comment. A write on an
   * fd that was NOT opened for write (or on an already-closed fd) still
   * throws: that combination has no truncate baseline to buffer against and
   * signals a genuine caller bug, not the fork/clone race this fallback
   * exists for.
   */
  writeSync(fd: number, data: Uint8Array | string): number {
    const entry = fdTable.get(fd);
    if (!entry) throw new Error(`writeSync: invalid fd ${fd}`);
    const buf = typeof data === "string" ? new TextEncoder().encode(data) : data;
    const handle = getCachedSyncHandle(entry.parts);
    if (!handle) {
      if (!entry.openedForWrite) {
        throw new Error(notPrimed("writeSync", entry.parts.join("/")));
      }
      const key = entry.parts.join("/");
      deferredWrites.push({ mode: "append", key, parts: entry.parts, data: new Uint8Array(buf) });
      entry.pos += buf.byteLength;
      shadowSetFile(entry.parts, entry.pos);
      return buf.byteLength;
    }
    const written = handle.write(buf, { at: entry.pos });
    entry.pos += written;
    handle.flush();
    shadowSetFile(entry.parts, entry.pos);
    return written;
  }

  /** Release the fd allocated by openSync. */
  closeSync(fd: number): void {
    fdTable.delete(fd);
  }

  // ----- Internal: raw sync-API variants accepting Node-style options -----
  //
  // The dispatcher in `src/stubs/node-fs.ts` calls these for paths under the
  // OPFS mount.  They accept the option shapes pi-coding-agent passes in
  // (encoding for read, recursive for mkdir, etc.) and return the legacy
  // shapes those callers expect.

  /** readFileSync with full Node-style options: returns Uint8Array or string. */
  readFileSyncRaw(rel: string, options?: ReadFileOptions): Buffer | string {
    const parts = this.pathParts(rel);
    const path = this.fullPath(rel);
    const handle = getCachedSyncHandle(parts);
    const encoding =
      typeof options === "string"
        ? options
        : (options as { encoding?: string } | null | undefined)?.encoding;
    if (!handle) {
      // If the path isn't even in our shadow tree, the caller is reading
      // something we don't model (e.g. a transitive dep peeking at its own
      // package.json). Return a synthetic package.json or surface as ENOENT.
      if (shadowLookup(parts) === undefined) {
        if (path.endsWith("/package.json") || path === "package.json") {
          return encoding
            ? SYNTHETIC_PACKAGE_JSON
            : Buffer.from(SYNTHETIC_PACKAGE_JSON, "utf-8");
        }
        throw enoent("open", path);
      }
      // Check if this path has buffered (deferred) writes — if so, reconstruct
      // the current content from the buffer so reads immediately after a
      // buffered write work correctly (e.g. SessionManager.open after fork).
      const key = parts.join("/");
      const ops = deferredWrites.filter((op) => op.key === key);
      if (ops.length > 0) {
        let content = new Uint8Array(0);
        for (const op of ops) {
          if (op.mode === "write") {
            content = op.data as Uint8Array<ArrayBuffer>;
          } else {
            const merged = new Uint8Array(content.byteLength + op.data.byteLength);
            merged.set(content, 0);
            merged.set(op.data, content.byteLength);
            content = merged;
          }
        }
        return encoding
          ? new TextDecoder(encoding === "utf8" || encoding === "utf-8" ? "utf-8" : encoding).decode(content)
          : Buffer.from(content);
      }
      throw new Error(notPrimed("readFileSync", path));
    }
    const size = handle.getSize();
    const buf = new Uint8Array(size);
    handle.read(buf, { at: 0 });
    return encoding
      ? new TextDecoder(encoding === "utf8" || encoding === "utf-8" ? "utf-8" : encoding).decode(buf)
      : Buffer.from(buf);
  }

  /** writeFileSync accepting string or Uint8Array data. */
  writeFileSyncRaw(rel: string, data: string | Uint8Array): void {
    const parts = this.pathParts(rel);
    const path = this.fullPath(rel);
    const handle = getCachedSyncHandle(parts);
    const buf =
      typeof data === "string" ? new TextEncoder().encode(data) : new Uint8Array(data);
    if (!handle) {
      // Sync handle not yet primed (e.g. a newly-forked session file). Buffer
      // the write and it will be flushed by the next drainWriteBuffer() call.
      const key = parts.join("/");
      // A full write supersedes any previous deferred ops for this path.
      // Remove prior ops for this key and push the new write.
      const start = deferredWrites.findIndex((op) => op.key === key);
      if (start !== -1) {
        let end = start;
        while (end < deferredWrites.length && deferredWrites[end]!.key === key) end++;
        deferredWrites.splice(start, end - start);
      }
      deferredWrites.push({ mode: "write", key, parts, data: buf });
      // Update the shadow tree so subsequent existsSync / statSync etc. see the
      // file immediately even before the handle is primed.
      shadowSetFile(parts, buf.byteLength);
      return;
    }
    handle.truncate(0);
    const written = handle.write(buf, { at: 0 });
    if (written !== buf.byteLength) {
      throw new Error(`writeFileSync: short write for "${path}" (${written}/${buf.byteLength} bytes)`);
    }
    handle.flush();
    shadowSetFile(parts, buf.byteLength);
  }

  /** mkdirSync with Node-style options. Recursive matches existing semantics. */
  mkdirSyncRaw(
    rel: string,
    options?: { recursive?: boolean; mode?: number } | number,
  ): void {
    const parts = this.pathParts(rel);
    const path = this.fullPath(rel);
    if (parts.length === 0) return; // Root always exists.

    const recursive =
      typeof options === "object" && options !== null ? (options.recursive ?? false) : false;

    const existing = shadowLookup(parts);
    if (existing) {
      if (existing.kind === "dir" && recursive) return; // idempotent in recursive mode
      if (!recursive) throw new Error(`EEXIST: file already exists, mkdir '${path}'`);
      // existing.kind === "file" with recursive=true is an error in Node too
      throw new Error(`EEXIST: file already exists, mkdir '${path}'`);
    }

    if (!recursive) {
      // Parent must exist in shadow
      const parent = shadowLookup(parts.slice(0, -1));
      if (!parent || parent.kind !== "dir") {
        throw new Error(`ENOENT: no such file or directory, mkdir '${path}'`);
      }
    }

    // Update shadow tree only — actual OPFS dir is created lazily on first
    // file access (resolveFile uses getDirectoryHandle({create:true})).
    shadowEnsureDir(parts);
  }

  /** Synchronous shadow-tree readdir returning bare names (legacy shape). */
  readdirSyncRaw(rel: string): string[] {
    const parts = this.pathParts(rel);
    const node = shadowLookup(parts);
    if (!node || node.kind !== "dir") {
      throw new Error(`ENOENT: no such file or directory, scandir '${this.fullPath(rel)}'`);
    }
    return Array.from(node.children.keys());
  }

  /** statSync returning the legacy `StatResult` shape with method accessors. */
  statSyncRaw(rel: string): StatResult {
    const parts = this.pathParts(rel);
    const node = shadowLookup(parts);
    if (!node) throw new Error(`ENOENT: no such file or directory, stat '${this.fullPath(rel)}'`);
    const isFile = node.kind === "file";
    const size = isFile ? (node as { size: number }).size : 0;
    const mtime = new Date(node.mtimeMs);
    return {
      size,
      mtime,
      mtimeMs: node.mtimeMs,
      atime: mtime,    // OPFS exposes nothing; reuse mtime
      ctime: mtime,
      birthtime: mtime,
      isFile: () => isFile,
      isDirectory: () => !isFile,
      isSymbolicLink: () => false,
      isBlockDevice: () => false,
      isCharacterDevice: () => false,
      isFIFO: () => false,
      isSocket: () => false,
    };
  }

  /** unlinkSync — internal helper used by `rmSync(rel)` and `unlinkSync(rel)`. */
  unlinkSyncRaw(rel: string): void {
    const parts = this.pathParts(rel);
    try {
      evictHandle(parts.join("/"));
    } catch {
      // evictHandle throws in Node/vitest env (OPFS not available); shadow
      // removal below still proceeds correctly.
    }
    shadowRemove(parts);
    // TODO(phase-4a-task-9): replace fire-and-forget with a tracked pending-deletion
    // set that the worker pruning sweep flushes. Today, a session re-creation with
    // the same path between unlink and OPFS removeEntry would race.
    void (async () => {
      if (parts.length === 0) return;
      try {
        const dir = await resolveDir(parts.slice(0, -1));
        await dir.removeEntry(parts[parts.length - 1]!);
      } catch {
        // Best-effort — ignore errors.
      }
    })();
  }
}

// ---------------------------------------------------------------------------
// Legacy StatResult shape (with method accessors)
//
// Plan B preserves the existing shape so pi-coding-agent's SessionManager and
// node-fs-promises.ts continue to work without modification.  The mount-typed
// `FileStats` is the plain-boolean variant returned by the standard sync API.
// ---------------------------------------------------------------------------

export interface StatResult {
  size: number;
  mtime: Date;
  mtimeMs: number;
  atime: Date;
  ctime: Date;
  birthtime: Date;
  isFile(): boolean;
  isDirectory(): boolean;
  isSymbolicLink(): boolean;
  isBlockDevice(): boolean;
  isCharacterDevice(): boolean;
  isFIFO(): boolean;
  isSocket(): boolean;
}
