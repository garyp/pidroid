// OPFS root accessor and sync handle pool.
//
// This module is designed to run in a dedicated Web Worker where
// `createSyncAccessHandle` is available. In Vitest's Node environment
// (where `navigator` is undefined) every export is a throwing stub so that
// importing the module does not crash tests.

const isOpfsEnv =
  typeof navigator !== "undefined" &&
  typeof (navigator.storage as StorageManager | undefined)?.getDirectory === "function";

const NOT_AVAILABLE_MSG = "OPFS not available in this environment";

// ---------------------------------------------------------------------------
// Stub branch — Vitest / Node environment
// ---------------------------------------------------------------------------

if (!isOpfsEnv) {
  // We re-export via module-level assignment below (see the conditional
  // exports at the bottom of this file). TypeScript/ESM requires all exports
  // to be declared at the top level, so we declare everything unconditionally
  // and assign the right implementation depending on the branch.
}

// ---------------------------------------------------------------------------
// Real implementations (only executed when isOpfsEnv is true)
// ---------------------------------------------------------------------------

// Resolved once per worker lifetime; avoids top-level await.
const rootPromise: Promise<FileSystemDirectoryHandle> | null = isOpfsEnv
  ? navigator.storage.getDirectory()
  : null;

async function _getOPFSRoot(): Promise<FileSystemDirectoryHandle> {
  return rootPromise!;
}

async function _resolveDir(parts: string[]): Promise<FileSystemDirectoryHandle> {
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
  const dir = await _resolveDir(parts.slice(0, -1));
  return dir.getFileHandle(parts[parts.length - 1], { create });
}

// Pool of open sync handles, keyed by canonical path ("a/b/c.json").
const _syncHandlePool: Map<string, FileSystemSyncAccessHandle> = new Map();

async function _getSyncHandle(parts: string[]): Promise<FileSystemSyncAccessHandle> {
  const key = parts.join("/");
  const cached = _syncHandlePool.get(key);
  if (cached !== undefined) return cached;
  const fileHandle = await _resolveFile(parts, true);
  const handle = await fileHandle.createSyncAccessHandle();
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

export const evictHandle: (key: string) => void = isOpfsEnv ? _evictHandle : _stubSync;
