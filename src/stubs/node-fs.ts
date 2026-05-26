// OPFS-backed node:fs stub.
//
// Sync methods (readFileSync, writeFileSync, appendFileSync, existsSync,
// mkdirSync, readdirSync, statSync, unlinkSync, rmSync, realpathSync) are
// wired to OPFS via a synchronous handle pool and an in-memory shadow tree.
//
// The shadow tree tracks directory hierarchy and file sizes for the sync
// existence / listing / stat queries that cannot be answered via an async
// OPFS traversal.
//
// Contract for callers:
//   1. Call `await initOPFSStub()` once at worker startup.  This walks OPFS
//      and populates the shadow tree plus pre-opens sync handles for every
//      existing file.
//   2. Before SessionManager first touches a NEW file, call
//      `await primeSyncHandle(pathParts(path))` so the handle is in the pool.
//   3. Thereafter all sync I/O will find the handle and succeed.
//
// Methods NOT backed by OPFS (keep throwing): lstatSync, copyFileSync,
// accessSync, createWriteStream, createReadStream, readFile, writeFile,
// mkdir, stat, lstat, access, readdir, rm (async), chmodSync, renameSync,
// open, watch, promises.*.

import { Buffer } from "buffer";
import {
  getCachedSyncHandle,
  evictHandle,
  evictHandlesUnder,
  getOPFSRoot,
  resolveDir,
  primeSyncHandle as _primeSyncHandle,
} from "../agent/opfs-fs-root";

// Re-export primeSyncHandle so callers can import it directly from this module.
export { primeSyncHandle } from "../agent/opfs-fs-root";

// ---------------------------------------------------------------------------
// Deferred write buffer
//
// When writeFileSync / appendFileSync is called for a path that has not yet
// been primed (i.e. no sync handle exists in the pool), we cannot open the
// handle synchronously.  Rather than throwing, we buffer the write so the
// upstream code (e.g. SessionManager._rewriteFile during clone/fork) doesn't
// crash.  Callers that create new session files must call
// `await drainWriteBuffer()` after any async operation that may have produced
// a buffered write, before attempting further sync I/O on those paths.
// ---------------------------------------------------------------------------

type DeferredWrite =
  | { mode: "write"; key: string; parts: string[]; data: Uint8Array }
  | { mode: "append"; key: string; parts: string[]; data: Uint8Array };

// Stored on globalThis so all Vite-bundled copies of this module share one
// buffer (same design as the shadow tree and handle pool).
const _DEFERRED_KEY = "__pidroid_opfs_deferred_writes__";
type GlobalWithDeferred = typeof globalThis & { [_DEFERRED_KEY]?: DeferredWrite[] };
if (!(globalThis as GlobalWithDeferred)[_DEFERRED_KEY]) {
  (globalThis as GlobalWithDeferred)[_DEFERRED_KEY] = [];
}
const deferredWrites = (globalThis as GlobalWithDeferred)[_DEFERRED_KEY] as DeferredWrite[];

/**
 * Flush any buffered writes that were deferred because their OPFS sync handle
 * was not yet primed.  For each deferred path, primes the handle first, then
 * replays the buffered writes in order.
 *
 * Must be awaited after any code path (fork/clone) that can create new OPFS
 * files synchronously before the handle is in the pool.
 *
 * IMPORTANT: entries are only removed from deferredWrites AFTER they have been
 * successfully replayed.  If primeSyncHandle or a write throws mid-loop (e.g.
 * OPFS quota exhausted), the remaining buffered writes are preserved so the
 * caller can observe a loud failure with recoverable state rather than silent
 * data loss.  Any error encountered is re-thrown immediately.
 *
 * TODO: the cleaner long-term fix is to pre-prime the OPFS handle for the new
 * session path BEFORE calling runtime.fork() in pi-rpc-server.ts, which would
 * eliminate the need for this buffer entirely.  Track as a follow-up issue.
 */
export async function drainWriteBuffer(): Promise<void> {
  if (deferredWrites.length === 0) return;

  // Group pending ops by key, preserving order within each key.
  // We snapshot the keys in the order they first appear so we process paths
  // in arrival order.
  const keyOrder: string[] = [];
  const grouped = new Map<string, DeferredWrite[]>();
  for (const op of deferredWrites) {
    let ops = grouped.get(op.key);
    if (!ops) { ops = []; grouped.set(op.key, ops); keyOrder.push(op.key); }
    ops.push(op);
  }

  // Process one path at a time.  Only remove entries for a path after all of
  // its ops have been replayed successfully — this preserves partial progress
  // when a failure occurs mid-loop.
  for (const key of keyOrder) {
    const ops = grouped.get(key)!;
    const firstOp = ops[0]!;
    // Prime the OPFS handle (creates the file if missing).
    // If this throws, the entries for this path (and all subsequent paths)
    // remain in deferredWrites and the error propagates to the caller.
    await _primeSyncHandle(firstOp.parts);
    const handle = getCachedSyncHandle(firstOp.parts)!;
    // Replay the writes in order.
    for (const op of ops) {
      if (op.mode === "write") {
        handle.truncate(0);
        handle.write(op.data, { at: 0 });
        handle.flush();
        shadowSetFile(firstOp.parts, op.data.byteLength);
      } else {
        const offset = handle.getSize();
        handle.write(op.data, { at: offset });
        handle.flush();
        shadowSetFile(firstOp.parts, offset + op.data.byteLength);
      }
    }
    // All ops for this path succeeded — remove them from the live buffer.
    const start = deferredWrites.findIndex((op) => op.key === key);
    if (start !== -1) {
      deferredWrites.splice(start, ops.length);
    }
  }
}

// ---------------------------------------------------------------------------
// Path translation
// ---------------------------------------------------------------------------

function pathParts(p: string): string[] {
  let s = p;
  if (s.startsWith("/")) s = s.slice(1);
  return s.split("/").filter((part) => part.length > 0);
}

// ---------------------------------------------------------------------------
// Shadow tree
// ---------------------------------------------------------------------------

// TODO: prune shadow entries for closed sessions during the worker's idle
// sweep. Today, every historical JSONL stays in RAM forever.
type ShadowEntry =
  | { kind: "file"; size: number; mtimeMs: number }
  | { kind: "dir"; children: Map<string, ShadowEntry>; mtimeMs: number };

// Store the shadow root on globalThis so that all module instances (the live
// source file AND any Vite-pre-bundled copies inlined into vendor chunks) share
// the same tree.  Without this, Vite's dep-optimisation bundles our stubs into
// @earendil-works_pi-coding-agent and creates a second shadowRoot that never
// receives the mkdirSync / appendFileSync calls made by SessionManager, making
// SessionManager.list() always return [].
const _SHADOW_ROOT_KEY = "__pidroid_opfs_shadow_root__";
type GlobalWithShadow = typeof globalThis & { [_SHADOW_ROOT_KEY]?: ShadowEntry };
if (!(globalThis as GlobalWithShadow)[_SHADOW_ROOT_KEY]) {
  (globalThis as GlobalWithShadow)[_SHADOW_ROOT_KEY] = {
    kind: "dir",
    children: new Map(),
    mtimeMs: Date.now(),
  };
}
const shadowRoot = (globalThis as GlobalWithShadow)[_SHADOW_ROOT_KEY] as ShadowEntry & {
  kind: "dir";
  children: Map<string, ShadowEntry>;
};

function shadowLookup(parts: string[]): ShadowEntry | undefined {
  let node: ShadowEntry = shadowRoot;
  for (const part of parts) {
    if (node.kind !== "dir") return undefined;
    const next = node.children.get(part);
    if (next === undefined) return undefined;
    node = next;
  }
  return node;
}

function shadowEnsureDir(parts: string[]): ShadowEntry & { kind: "dir" } {
  let node = shadowRoot as ShadowEntry & { kind: "dir" };
  for (const part of parts) {
    let next = node.children.get(part);
    if (!next || next.kind !== "dir") {
      next = { kind: "dir", children: new Map(), mtimeMs: Date.now() };
      node.children.set(part, next);
    }
    node = next as ShadowEntry & { kind: "dir" };
  }
  return node;
}

function shadowSetFile(parts: string[], size: number, mtimeMs: number = Date.now()): void {
  if (parts.length === 0) throw new Error("shadowSetFile: empty parts");
  const dir = shadowEnsureDir(parts.slice(0, -1));
  dir.children.set(parts[parts.length - 1]!, { kind: "file", size, mtimeMs });
  dir.mtimeMs = mtimeMs;
}

function shadowRemove(parts: string[]): void {
  if (parts.length === 0) return;
  const dir = shadowLookup(parts.slice(0, -1));
  if (!dir || dir.kind !== "dir") return;
  dir.children.delete(parts[parts.length - 1]!);
}

// ---------------------------------------------------------------------------
// OPFS bootstrap
// ---------------------------------------------------------------------------

// TODO: parallelize handle priming with Promise.all in chunks of 16–32 once
// we have realistic session counts to benchmark against. Today's serial scan
// could be slow at scale.
async function populateShadow(
  dir: FileSystemDirectoryHandle,
  parts: string[]
): Promise<void> {
  // FileSystemDirectoryHandle is async-iterable as [name, handle] pairs but
  // some TS lib versions don't expose `entries()` — use the protocol directly.
  for await (const [name, handle] of dir as unknown as AsyncIterable<
    [string, FileSystemHandle]
  >) {
    const childParts = [...parts, name];
    if (handle.kind === "file") {
      const file = await (handle as FileSystemFileHandle).getFile();
      shadowSetFile(childParts, file.size, file.lastModified);
      // Pre-open a sync handle so subsequent sync I/O finds it cached.
      await _primeSyncHandle(childParts);
    } else {
      shadowEnsureDir(childParts);
      await populateShadow(handle as FileSystemDirectoryHandle, childParts);
    }
  }
}

/**
 * Async bootstrap — call once at worker startup before constructing
 * AgentSessionRuntime / SessionManager.
 *
 * Walks the OPFS root, populates the in-memory shadow tree, and pre-opens
 * sync handles for every existing file.  Safe to call in Node/vitest (no-op).
 */
export async function initOPFSStub(): Promise<void> {
  if (
    typeof navigator === "undefined" ||
    typeof (navigator.storage as StorageManager | undefined)?.getDirectory !== "function"
  ) {
    // Running in Node / vitest — nothing to do.
    return;
  }
  try {
    const root = await getOPFSRoot();
    await populateShadow(root, []);
  } catch (e) {
    console.error("[opfs-stub] initOPFSStub failed:", e);
    throw e;
  }
}

// ---------------------------------------------------------------------------
// Helpers used by notAvailable
// ---------------------------------------------------------------------------

const notAvailable = (name: string): ((...args: unknown[]) => never) =>
  (..._args: unknown[]): never => {
    throw new Error(
      `node:fs.${name} is not available — I/O must go through Operations interfaces`
    );
  };

// ---------------------------------------------------------------------------
// OPFS-backed sync methods
// ---------------------------------------------------------------------------

type ReadFileOptions =
  | string
  | { encoding?: string; flag?: string }
  | null
  | undefined;

function enoent(syscall: string, path: string): NodeJS.ErrnoException {
  // Mimic Node's fs.readFileSync ENOENT shape so transitive deps that wrap
  // readFileSync in try/catch (looking for fs error codes) fall through.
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

export function readFileSync(
  path: string,
  options?: ReadFileOptions
): Buffer | string {
  const parts = pathParts(path);
  const handle = getCachedSyncHandle(parts);
  const encoding =
    typeof options === "string" ? options : (options as { encoding?: string } | null | undefined)?.encoding;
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
    throw new Error(
      `readFileSync: OPFS handle not primed for "${path}" — call primeSyncHandle() first`
    );
  }
  const size = handle.getSize();
  const buf = new Uint8Array(size);
  handle.read(buf, { at: 0 });
  return encoding
    ? new TextDecoder(encoding === "utf8" || encoding === "utf-8" ? "utf-8" : encoding).decode(buf)
    : Buffer.from(buf);
}

type WriteFileOptions =
  | string
  | { encoding?: string; flag?: string; mode?: number }
  | null
  | undefined;

export function writeFileSync(
  path: string,
  data: string | Uint8Array,
  _options?: WriteFileOptions
): void {
  const parts = pathParts(path);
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

export function appendFileSync(
  path: string,
  data: string | Uint8Array,
  _options?: WriteFileOptions
): void {
  const parts = pathParts(path);
  const handle = getCachedSyncHandle(parts);
  const buf =
    typeof data === "string" ? new TextEncoder().encode(data) : new Uint8Array(data);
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
    throw new Error(`appendFileSync: short write for "${path}" (${written}/${buf.byteLength} bytes)`);
  }
  handle.flush();
  shadowSetFile(parts, offset + written);  // use actual written count
}

export function existsSync(path: string): boolean {
  return shadowLookup(pathParts(path)) !== undefined;
}

export function mkdirSync(
  path: string,
  options?: { recursive?: boolean; mode?: number } | number
): void {
  const parts = pathParts(path);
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

export function unlinkSync(path: string): void {
  const parts = pathParts(path);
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

export function rmSync(
  path: string,
  options?: { recursive?: boolean; force?: boolean }
): void {
  if (options?.recursive) {
    const parts = pathParts(path);
    // Evict any pooled sync handles for files inside this subtree before
    // tearing down OPFS and shadow.
    try { evictHandlesUnder(parts.join("/")); } catch {}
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
    unlinkSync(path);
  }
}

export function readdirSync(
  path: string,
  _options?: unknown
): string[] {
  const node = shadowLookup(pathParts(path));
  if (!node || node.kind !== "dir") {
    throw new Error(`ENOENT: no such file or directory, scandir '${path}'`);
  }
  return Array.from(node.children.keys());
}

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

export function statSync(path: string): StatResult {
  const node = shadowLookup(pathParts(path));
  if (!node) throw new Error(`ENOENT: no such file or directory, stat '${path}'`);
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

function _realpathSyncFn(path: string): string {
  return path;
}

export const realpathSync = Object.assign(_realpathSyncFn, {
  native: (path: string): string => path,
});

// ---------------------------------------------------------------------------
// openSync / readSync / closeSync — lightweight fd shim backed by OPFS
// ---------------------------------------------------------------------------

// Simple fd table mapping integer fds to OPFS sync handles (read-only paths).
type FdEntry = { parts: string[]; pos: number };
const fdTable = new Map<number, FdEntry>();
let nextFd = 100; // start above stdio fds

export function openSync(path: string, _flags: string | number, _mode?: number): number {
  const parts = pathParts(path);
  const fd = nextFd++;
  fdTable.set(fd, { parts, pos: 0 });
  return fd;
}

export function readSync(
  fd: number,
  buffer: Uint8Array | Buffer,
  offset: number,
  length: number,
  position: number | null
): number {
  const entry = fdTable.get(fd);
  if (!entry) throw new Error(`readSync: invalid fd ${fd}`);
  const handle = getCachedSyncHandle(entry.parts);
  if (!handle) {
    throw new Error(
      `readSync: OPFS handle not primed for "${entry.parts.join("/")}" — call primeSyncHandle() first`
    );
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

export function closeSync(fd: number): void {
  fdTable.delete(fd);
}

// ---------------------------------------------------------------------------
// Methods NOT backed by OPFS — keep throwing
// ---------------------------------------------------------------------------

export const lstatSync = notAvailable("lstatSync");
export const readlinkSync = notAvailable("readlinkSync");
export const copyFileSync = notAvailable("copyFileSync");
export const accessSync = notAvailable("accessSync");
export const createWriteStream = notAvailable("createWriteStream");
export const createReadStream = notAvailable("createReadStream");
export const readFile = notAvailable("readFile");
export const writeFile = notAvailable("writeFile");
export const mkdir = notAvailable("mkdir");
export const stat = notAvailable("stat");
export const lstat = notAvailable("lstat");
export const access = notAvailable("access");
export const readdir = notAvailable("readdir");
export const rm = notAvailable("rm");
export const chmodSync = notAvailable("chmodSync");
export const renameSync = notAvailable("renameSync");
export const open = notAvailable("open");
export const watch = notAvailable("watch");
export const watchFile = notAvailable("watchFile");
export const unwatchFile = notAvailable("unwatchFile");

// fs.constants — used for file access mode checks (F_OK, R_OK, W_OK, X_OK)
export const constants = { F_OK: 0, R_OK: 4, W_OK: 2, X_OK: 1 };

export const promises = {
  /**
   * Async readdir — wraps the sync shadow tree so SessionManager.list() and
   * the prune sweep can enumerate session files without crashing.
   * Returns file/directory names (not full paths), matching Node.js semantics.
   */
  readdir: async (path: string): Promise<string[]> => readdirSync(path),
  /**
   * Async readFile — wraps readFileSync so buildSessionInfo() can read session
   * JSONL files when building the session list (SessionManager.list()).
   */
  readFile: async (
    path: string,
    options?: string | { encoding?: string } | null,
  ): Promise<string | Buffer> => readFileSync(path, options as ReadFileOptions),
  /**
   * Async stat — wraps statSync so buildSessionInfo() can obtain mtime for
   * session sorting in SessionManager.list().
   */
  stat: async (path: string): Promise<StatResult> => statSync(path),
  writeFile: notAvailable("promises.writeFile"),
  mkdir: notAvailable("promises.mkdir"),
  access: notAvailable("promises.access"),
  rm: notAvailable("promises.rm"),
};

export default {
  readFileSync,
  writeFileSync,
  appendFileSync,
  mkdirSync,
  existsSync,
  readdirSync,
  statSync,
  unlinkSync,
  rmSync,
  realpathSync,
  openSync,
  readSync,
  closeSync,
  lstatSync,
  readlinkSync,
  copyFileSync,
  accessSync,
  createWriteStream,
  createReadStream,
  readFile,
  writeFile,
  mkdir,
  stat,
  lstat,
  access,
  readdir,
  rm,
  chmodSync,
  renameSync,
  open,
  watch,
  watchFile,
  unwatchFile,
  constants,
  promises,
  initOPFSStub,
};
