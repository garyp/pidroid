// src/agent/fs-drivers/opfs-state.ts
//
// OPFS layer-1 state owned by OpfsDriver.
//
// Three pieces of state live here:
//   1. The in-memory shadow tree — tracks directory hierarchy and file sizes
//      for sync existence / listing / stat queries that cannot be answered
//      via an async OPFS traversal.
//   2. The deferred-write buffer — buffers sync writes for paths whose OPFS
//      sync handle is not yet primed, so SessionManager-style synchronous
//      I/O on newly-created files doesn't crash.
//   3. The boot helpers — `initOPFSStub` walks the OPFS root to populate the
//      shadow tree. It does not pre-open sync handles; priming is done
//      explicitly at each read site.
//
// All state is stored on `globalThis` via `__pidroid_opfs_*` keys so that
// Vite's dep-optimiser (which may pre-bundle copies of this module into
// vendor chunks) sees the same buffer/shadow root regardless of which
// module instance loaded first.
//
// Pre-Plan-B these helpers lived inside `src/stubs/node-fs.ts`. Plan B
// Task 3.2 moved them here so OpfsDriver could become the source of truth
// for OPFS-backed sync I/O and node-fs.ts could shrink to a thin layer-1
// dispatcher.

import {
  getCachedSyncHandle,
  getOPFSRoot,
  primeSyncHandle as _primeSyncHandle,
} from "../opfs-fs-root";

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

export type DeferredWrite =
  | { mode: "write"; key: string; parts: string[]; data: Uint8Array }
  | { mode: "append"; key: string; parts: string[]; data: Uint8Array };

// Stored on globalThis so all Vite-bundled copies of this module share one
// buffer (same design as the shadow tree and handle pool).
const _DEFERRED_KEY = "__pidroid_opfs_deferred_writes__";
type GlobalWithDeferred = typeof globalThis & { [_DEFERRED_KEY]?: DeferredWrite[] };
if (!(globalThis as GlobalWithDeferred)[_DEFERRED_KEY]) {
  (globalThis as GlobalWithDeferred)[_DEFERRED_KEY] = [];
}
export const deferredWrites = (globalThis as GlobalWithDeferred)[_DEFERRED_KEY] as DeferredWrite[];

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
// Shadow tree
// ---------------------------------------------------------------------------

// TODO: prune shadow entries for closed sessions during the worker's idle
// sweep. Today, every historical JSONL stays in RAM forever.
export type ShadowEntry =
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
export const shadowRoot = (globalThis as GlobalWithShadow)[_SHADOW_ROOT_KEY] as ShadowEntry & {
  kind: "dir";
  children: Map<string, ShadowEntry>;
};

export function shadowLookup(parts: string[]): ShadowEntry | undefined {
  let node: ShadowEntry = shadowRoot;
  for (const part of parts) {
    if (node.kind !== "dir") return undefined;
    const next = node.children.get(part);
    if (next === undefined) return undefined;
    node = next;
  }
  return node;
}

export function shadowEnsureDir(parts: string[]): ShadowEntry & { kind: "dir" } {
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

export function shadowSetFile(parts: string[], size: number, mtimeMs: number = Date.now()): void {
  if (parts.length === 0) throw new Error("shadowSetFile: empty parts");
  const dir = shadowEnsureDir(parts.slice(0, -1));
  dir.children.set(parts[parts.length - 1]!, { kind: "file", size, mtimeMs });
  dir.mtimeMs = mtimeMs;
}

export function shadowRemove(parts: string[]): void {
  if (parts.length === 0) return;
  const dir = shadowLookup(parts.slice(0, -1));
  if (!dir || dir.kind !== "dir") return;
  dir.children.delete(parts[parts.length - 1]!);
}

// ---------------------------------------------------------------------------
// OPFS bootstrap
// ---------------------------------------------------------------------------

// Populates the in-memory shadow tree (directory hierarchy + file metadata)
// for sync existence / listing / stat queries. It deliberately does NOT
// pre-open sync handles: handle priming is the caller's responsibility via
// explicit primeSyncHandle() calls at each read site, so this walk stays
// near-constant regardless of file count. See
// docs/superpowers/specs/2026-07-21-opfs-handle-priming-separation-design.md.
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
 * Walks the OPFS root and populates the in-memory shadow tree for sync
 * existence / listing / stat correctness.  It does NOT pre-open sync handles:
 * callers must prime handles explicitly before reading a file that may have
 * been written in a previous session (see the handle-priming-separation
 * design doc).  Safe to call in Node/vitest (no-op).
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
