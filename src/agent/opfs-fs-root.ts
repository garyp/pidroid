// OPFS root accessor and sync handle pool.
//
// This module is designed to run in a dedicated Web Worker where
// `createSyncAccessHandle` is available. In Vitest's Node environment
// (where `navigator` is undefined) every export is a throwing stub so that
// importing the module does not crash tests.

const isOpfsEnv =
  typeof navigator !== "undefined" &&
  typeof (navigator.storage as StorageManager | undefined)?.getDirectory === "function";

export const NOT_AVAILABLE_MSG = "OPFS not available in this environment";

// ---------------------------------------------------------------------------
// Real implementations (only executed when isOpfsEnv is true)
// ---------------------------------------------------------------------------

// Lazy root promise — initialized on first call so that a transient failure
// does not poison the worker forever. Clearing `_rootPromise` on a catch path
// provides a retry mechanism if needed in the future.
let _rootPromise: Promise<FileSystemDirectoryHandle> | undefined;
async function _getOPFSRoot(): Promise<FileSystemDirectoryHandle> {
  if (!_rootPromise) _rootPromise = navigator.storage.getDirectory();
  return _rootPromise;
}

function _validateParts(parts: readonly string[]): void {
  for (const p of parts) {
    if (p === "" || p.includes("/") || p === "." || p === "..") {
      throw new Error(`Invalid path segment: ${JSON.stringify(p)}`);
    }
  }
}

async function _resolveDir(parts: string[]): Promise<FileSystemDirectoryHandle> {
  _validateParts(parts);
  let dir = await _getOPFSRoot();
  for (const part of parts) {
    dir = await dir.getDirectoryHandle(part, { create: true });
  }
  return dir;
}

async function _resolveFile(
  parts: string[],
  create: boolean
): Promise<FileSystemFileHandle> {
  if (parts.length === 0) {
    throw new Error("resolveFile requires at least one path segment");
  }
  _validateParts(parts);
  const dir = await _resolveDir(parts.slice(0, -1));
  return dir.getFileHandle(parts[parts.length - 1]!, { create });
}

// TODO: consider LRU eviction if pool grows beyond a reasonable size. Acceptable
// today because each session uses a small fixed set of files (one handle per
// session JSONL file, ~handful per running session).
//
// Store on globalThis so that Vite's dep-optimiser (which inlines this module
// into the @earendil-works/pi-coding-agent pre-bundle) and the live source
// copy share the same handle pool.  Without this, primeSyncHandle() primes the
// live pool while appendFileSync/readFileSync look up the pre-bundled pool and
// find nothing, silently failing every OPFS write.
const _POOL_KEY = "__pidroid_opfs_sync_handle_pool__";
type GlobalWithPool = typeof globalThis & {
  [_POOL_KEY]?: Map<string, FileSystemSyncAccessHandle>;
};
if (!(globalThis as GlobalWithPool)[_POOL_KEY]) {
  (globalThis as GlobalWithPool)[_POOL_KEY] = new Map<string, FileSystemSyncAccessHandle>();
}
const _syncHandlePool = (globalThis as GlobalWithPool)[_POOL_KEY] as Map<
  string,
  FileSystemSyncAccessHandle
>;

async function _getSyncHandle(parts: string[]): Promise<FileSystemSyncAccessHandle> {
  _validateParts(parts);
  const key = parts.join("/");
  const cached = _syncHandlePool.get(key);
  if (cached !== undefined) return cached;
  const fileHandle = await _resolveFile(parts, true);
  let handle: FileSystemSyncAccessHandle;
  try {
    handle = await fileHandle.createSyncAccessHandle();
  } catch (cause) {
    throw new Error(
      `Failed to open sync access handle for ${key}; another worker may hold it`,
      { cause: cause as Error },
    );
  }
  _syncHandlePool.set(key, handle);
  return handle;
}

function _closeAllPooledHandles(): void {
  for (const handle of _syncHandlePool.values()) {
    try {
      handle.close();
    } catch {
      // Ignore errors on close; best-effort cleanup.
    }
  }
  _syncHandlePool.clear();
}

function _evictHandle(key: string): void {
  const handle = _syncHandlePool.get(key);
  if (handle !== undefined) {
    try {
      handle.close();
    } catch {
      // Ignore errors on close; best-effort cleanup.
    }
    _syncHandlePool.delete(key);
  }
}

const _evictHandlesUnder = (prefix: string): void => {
  const needle = prefix.endsWith("/") ? prefix : prefix + "/";
  // Snapshot keys to avoid mutation during iteration
  for (const key of [..._syncHandlePool.keys()]) {
    if (key === prefix || key.startsWith(needle)) {
      _evictHandle(key);
    }
  }
};

// ---------------------------------------------------------------------------
// Stub implementations (used in non-OPFS environments)
// ---------------------------------------------------------------------------

function _stubAsync(): Promise<never> {
  return Promise.reject(new Error(NOT_AVAILABLE_MSG));
}

function _stubSync(): never {
  throw new Error(NOT_AVAILABLE_MSG);
}

// ---------------------------------------------------------------------------
// Public exports — uniform shape in both branches
// ---------------------------------------------------------------------------

export const getOPFSRoot: () => Promise<FileSystemDirectoryHandle> = isOpfsEnv
  ? _getOPFSRoot
  : _stubAsync;

export const resolveDir: (parts: string[]) => Promise<FileSystemDirectoryHandle> = isOpfsEnv
  ? _resolveDir
  : _stubAsync;

export const resolveFile: (
  parts: string[],
  create: boolean
) => Promise<FileSystemFileHandle> = isOpfsEnv
  ? _resolveFile
  : _stubAsync;

export const syncHandlePool: Map<string, FileSystemSyncAccessHandle> = isOpfsEnv
  ? _syncHandlePool
  : new Map();

export const getSyncHandle: (parts: string[]) => Promise<FileSystemSyncAccessHandle> =
  isOpfsEnv ? _getSyncHandle : _stubAsync;

export const closeAllPooledHandles: () => void = isOpfsEnv
  ? _closeAllPooledHandles
  : _stubSync;

/**
 * Close and remove a pooled sync handle by canonical key (parts.join("/")).
 * No-op if the key is not present in the pool (idempotent).
 */
export const evictHandle: (key: string) => void = isOpfsEnv ? _evictHandle : _stubSync;

/** Evict and close all pooled sync handles whose canonical path starts with
 *  the given prefix (or equals it). Used by recursive rmSync. */
export const evictHandlesUnder: (prefix: string) => void = isOpfsEnv
  ? _evictHandlesUnder
  : (() => { throw new Error(NOT_AVAILABLE_MSG); }) as (prefix: string) => void;

/**
 * Pre-open and pool a sync handle for the given path, creating the file if it
 * does not already exist. Must be awaited BEFORE any sync I/O (writeFileSync,
 * readFileSync, appendFileSync) is performed on that path by SessionManager.
 */
export const primeSyncHandle: (parts: string[]) => Promise<void> = isOpfsEnv
  ? async (parts: string[]) => {
      await _getSyncHandle(parts);
    }
  : _stubAsync;

/**
 * Return the FileSystemDirectoryHandle for the OPFS directory where
 * SessionManager stores session JSONL files for the given cwd.
 *
 * SessionManager.create(cwd) computes the session directory as:
 *   getDefaultSessionDir(cwd) = join(getAgentDir(), "sessions", safePath)
 * where:
 *   getAgentDir() = join(homedir(), ".pi", "agent")
 *   homedir()     = "/home/user"  (per src/stubs/node-os.ts)
 *   safePath      = "--" + cwd.replace(/^[/\\]/, "").replace(/[/\\:]/g, "-") + "--"
 *
 * For VIRTUAL_CWD = "/" the resolved OPFS path is:
 *   /home/user/.pi/agent/sessions/----/
 * which maps to OPFS parts ["home", "user", ".pi", "agent", "sessions", "----"].
 *
 * The directory is created if it does not exist (create: true on every segment).
 * In non-OPFS environments the returned promise rejects with NOT_AVAILABLE_MSG.
 */
/**
 * OPFS path-parts for the directory where SessionManager stores session JSONL
 * files for `cwd` — the single source of the `safePath` computation shared by
 * `getOpfsSessionDirHandle` and the boot-time session-handle priming. Mirrors
 * upstream `getDefaultSessionDirPath` (see the doc comment above).
 */
export function opfsSessionDirParts(cwd: string = "/"): string[] {
  const safePrefix = cwd.replace(/^[/\\]/, "").replace(/[/\\:]/g, "-");
  const safePath = `--${safePrefix}--`;
  return ["home", "user", ".pi", "agent", "sessions", safePath];
}

async function _getOpfsSessionDirHandle(
  cwd: string = "/"
): Promise<FileSystemDirectoryHandle> {
  return _resolveDir(opfsSessionDirParts(cwd));
}

export const getOpfsSessionDirHandle: (
  cwd?: string
) => Promise<FileSystemDirectoryHandle> = isOpfsEnv
  ? _getOpfsSessionDirHandle
  : _stubAsync;

/**
 * Synchronous lookup for an already-pooled sync handle.
 * Returns the handle if it was previously primed via getSyncHandle /
 * primeSyncHandle, or undefined if the path has not been primed yet.
 *
 * Does NOT attempt to open a new handle — this is intentionally sync-only.
 */
export const getCachedSyncHandle: (
  parts: string[]
) => FileSystemSyncAccessHandle | undefined = isOpfsEnv
  ? (parts: string[]) => {
      try {
        _validateParts(parts);
      } catch {
        return undefined;
      }
      return _syncHandlePool.get(parts.join("/"));
    }
  : _stubSync;
