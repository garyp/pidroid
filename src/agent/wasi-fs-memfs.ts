// src/agent/wasi-fs-memfs.ts
//
// Phase 3c/T3 — Tiny in-memory filesystem tree used for /tmp and pipe files.
//
// MemFS is per-process: it lives inside ProcessState.fdTable and dies with the
// worker. There is NO OPFS persistence — that matches wash's semantics where
// "/tmp lasts as long as the shell session."
//
// Design:
//   - MemFsFile: a Uint8Array of contents + mtime.
//   - MemFsDir:  a Map<name, MemFsEntry> of children + mtime.
//   - MemFsRoot: the single root node. Owns the tree. Always starts empty.
//
// Public API (used by FdTable):
//   root.resolve(absPath) → MemFsEntry | undefined
//   root.create(absPath, "file" | "dir") → MemFsEntry  (mkdir-p parents)
//   root.remove(absPath) → void
//   root.list(absPath) → [name, MemFsEntry][]  (directory listing)

// ---------------------------------------------------------------------------
// Entry types
// ---------------------------------------------------------------------------

export interface MemFsFile {
  readonly kind: "file";
  contents: Uint8Array;
  mtimeMs: number;
}

export interface MemFsDir {
  readonly kind: "dir";
  children: Map<string, MemFsEntry>;
  mtimeMs: number;
}

export type MemFsEntry = MemFsFile | MemFsDir;

// ---------------------------------------------------------------------------
// Snapshot types — JSON-serializable representation of the MemFS tree.
// Used for passing MemFS state across Worker message boundaries (pipes).
// ---------------------------------------------------------------------------

export interface MemFsFileSnapshot {
  kind: "file";
  /** Base64-encoded file contents. */
  contents: string;
  mtimeMs: number;
}

export interface MemFsDirSnapshot {
  kind: "dir";
  children: Record<string, MemFsSnapshot>;
  mtimeMs: number;
}

export type MemFsSnapshot = MemFsFileSnapshot | MemFsDirSnapshot;

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

/**
 * Split an absolute POSIX path into its non-empty components.
 * "/" → []
 * "/a/b/c" → ["a", "b", "c"]
 */
function splitPath(absPath: string): string[] {
  return absPath.split("/").filter((s) => s.length > 0);
}

// ---------------------------------------------------------------------------
// MemFsRoot
// ---------------------------------------------------------------------------

export class MemFsRoot {
  private readonly _root: MemFsDir = (() => {
    // Pre-create /tmp as a directory so WASI path_open for the "/tmp" preopen
    // root always succeeds — even before any file has been written there.
    // Without this, `cd /tmp` fails with ERRNO_NOENT because MemFS starts empty.
    const tmpDir: MemFsDir = { kind: "dir", children: new Map(), mtimeMs: Date.now() };
    return {
      kind: "dir",
      children: new Map([["tmp", tmpDir]]),
      mtimeMs: Date.now(),
    } as MemFsDir;
  })();

  // -------------------------------------------------------------------------
  // resolve
  // -------------------------------------------------------------------------

  /**
   * Walk the tree and return the entry at `absPath`, or `undefined` if the
   * path doesn't exist.
   *
   * Passing "/" returns the root directory.
   */
  resolve(absPath: string): MemFsEntry | undefined {
    const parts = splitPath(absPath);
    let current: MemFsEntry = this._root;
    for (const part of parts) {
      if (current.kind !== "dir") {
        return undefined; // Can't descend into a file.
      }
      const child = current.children.get(part);
      if (child === undefined) {
        return undefined;
      }
      current = child;
    }
    return current;
  }

  // -------------------------------------------------------------------------
  // create
  // -------------------------------------------------------------------------

  /**
   * Ensure `absPath` exists in the tree, creating it (and all missing parent
   * directories) if needed.
   *
   * - If the node already exists at the path its kind must match `kind`,
   *   otherwise throws.
   * - If `kind === "dir"` this acts like `mkdir -p`.
   * - If `kind === "file"` the file is created empty.
   *
   * Returns the created (or already-existing) entry.
   */
  create(absPath: string, kind: "file" | "dir"): MemFsEntry {
    const parts = splitPath(absPath);
    if (parts.length === 0) {
      // Caller asked to "create" root — return it.
      return this._root;
    }

    let current: MemFsDir = this._root;

    // Walk / mkdir-p all parent directories.
    for (let i = 0; i < parts.length - 1; i++) {
      const name = parts[i]!;
      const existing = current.children.get(name);
      if (existing === undefined) {
        const newDir: MemFsDir = {
          kind: "dir",
          children: new Map(),
          mtimeMs: Date.now(),
        };
        current.children.set(name, newDir);
        current = newDir;
      } else if (existing.kind === "dir") {
        current = existing;
      } else {
        throw new Error(
          `[wasi-fs-memfs] create: path component "${parts.slice(0, i + 1).join("/")}" is a file, not a directory`,
        );
      }
    }

    // Handle the final component.
    const leafName = parts[parts.length - 1]!;
    const existing = current.children.get(leafName);
    if (existing !== undefined) {
      if (existing.kind !== kind) {
        throw new Error(
          `[wasi-fs-memfs] create: "${absPath}" already exists as a ${existing.kind}, requested ${kind}`,
        );
      }
      return existing;
    }

    const now = Date.now();
    let entry: MemFsEntry;
    if (kind === "file") {
      entry = { kind: "file", contents: new Uint8Array(0), mtimeMs: now };
    } else {
      entry = { kind: "dir", children: new Map(), mtimeMs: now };
    }
    current.children.set(leafName, entry);
    current.mtimeMs = now; // parent mtime updated on child creation
    return entry;
  }

  // -------------------------------------------------------------------------
  // remove
  // -------------------------------------------------------------------------

  /**
   * Remove the entry at `absPath`. Throws if the path doesn't exist, or if
   * trying to remove a non-empty directory.
   */
  remove(absPath: string): void {
    const parts = splitPath(absPath);
    if (parts.length === 0) {
      throw new Error("[wasi-fs-memfs] remove: cannot remove root");
    }

    // Walk to the parent.
    let current: MemFsDir = this._root;
    for (let i = 0; i < parts.length - 1; i++) {
      const name = parts[i]!;
      const child = current.children.get(name);
      if (!child || child.kind !== "dir") {
        throw new Error(`[wasi-fs-memfs] remove: parent path component not found: "${name}"`);
      }
      current = child;
    }

    const leafName = parts[parts.length - 1]!;
    const entry = current.children.get(leafName);
    if (entry === undefined) {
      throw new Error(`[wasi-fs-memfs] remove: "${absPath}" does not exist`);
    }
    if (entry.kind === "dir" && entry.children.size > 0) {
      throw new Error(`[wasi-fs-memfs] remove: "${absPath}" is a non-empty directory`);
    }
    current.children.delete(leafName);
    current.mtimeMs = Date.now();
  }

  // -------------------------------------------------------------------------
  // list
  // -------------------------------------------------------------------------

  /**
   * List the entries in the directory at `absPath`.
   * Throws if the path doesn't exist or is not a directory.
   */
  list(absPath: string): [string, MemFsEntry][] {
    const entry = this.resolve(absPath);
    if (entry === undefined) {
      throw new Error(`[wasi-fs-memfs] list: "${absPath}" does not exist`);
    }
    if (entry.kind !== "dir") {
      throw new Error(`[wasi-fs-memfs] list: "${absPath}" is not a directory`);
    }
    return Array.from(entry.children.entries());
  }

  // -------------------------------------------------------------------------
  // serialize / restore (for pipe MemFS sharing across spawn)
  // -------------------------------------------------------------------------

  /**
   * Serialize the entire MemFS tree into a JSON-serializable snapshot.
   *
   * File contents are base64-encoded so the snapshot can be posted via
   * Worker postMessage (structured-clone of Uint8Array would also work, but
   * base64 keeps the snapshot JSON-stringify-able for logging and persistence).
   */
  serialize(): MemFsSnapshot {
    return serializeEntry(this._root);
  }

  /**
   * Restore the MemFS tree from a snapshot, merging it into the existing tree.
   *
   * Entries present in the snapshot overwrite existing entries at the same path.
   * Entries NOT present in the snapshot are left untouched (merge, not replace).
   * This enables both full-tree rehydration (from memfsSnapshot in the run
   * message) and partial-diff application (from memfsDiff in the done message).
   */
  restore(snapshot: MemFsSnapshot): void {
    restoreEntry(this._root, snapshot);
  }

  // -------------------------------------------------------------------------
  // Internal access (for tests and FdTable)
  // -------------------------------------------------------------------------

  /** Return the raw root dir node (used by FdTable for direct manipulation). */
  get root(): MemFsDir {
    return this._root;
  }
}

// ---------------------------------------------------------------------------
// Serialization helpers (module-private)
// ---------------------------------------------------------------------------

function uint8ArrayToBase64(bytes: Uint8Array): string {
  // btoa operates on Latin-1 strings; build one byte at a time.
  let bin = "";
  for (let i = 0; i < bytes.length; i++) {
    bin += String.fromCharCode(bytes[i]!);
  }
  return btoa(bin);
}

function base64ToUint8Array(b64: string): Uint8Array {
  const bin = atob(b64);
  const result = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) {
    result[i] = bin.charCodeAt(i);
  }
  return result;
}

function serializeEntry(entry: MemFsEntry): MemFsSnapshot {
  if (entry.kind === "file") {
    return {
      kind: "file",
      contents: uint8ArrayToBase64(entry.contents),
      mtimeMs: entry.mtimeMs,
    };
  } else {
    const children: Record<string, MemFsSnapshot> = {};
    for (const [name, child] of entry.children) {
      children[name] = serializeEntry(child);
    }
    return { kind: "dir", children, mtimeMs: entry.mtimeMs };
  }
}

function restoreEntry(dir: MemFsDir, snapshot: MemFsSnapshot): void {
  if (snapshot.kind === "file") {
    // Replacing the root dir with a file is not meaningful — ignore silently.
    return;
  }
  for (const [name, childSnap] of Object.entries(snapshot.children)) {
    if (childSnap.kind === "file") {
      const existing = dir.children.get(name);
      if (existing === undefined) {
        // New entry — create it.
        const node: MemFsFile = {
          kind: "file",
          contents: base64ToUint8Array(childSnap.contents),
          mtimeMs: childSnap.mtimeMs,
        };
        dir.children.set(name, node);
      } else if (existing.kind === "file") {
        // Only overwrite if the snapshot has a STRICTLY NEWER mtimeMs.
        // This prevents a child's diff (which received the file via snapshot and
        // never modified it) from clobbering the parent's version that was
        // written via stdout routing (childFds.write) after the snapshot was taken.
        if (childSnap.mtimeMs > existing.mtimeMs) {
          existing.contents = base64ToUint8Array(childSnap.contents);
          existing.mtimeMs = childSnap.mtimeMs;
        }
      } else if (existing.kind === "dir") {
        // Snapshot says file but existing is a dir: only replace if the snapshot
        // is newer than the dir.
        if (childSnap.mtimeMs > existing.mtimeMs) {
          const node: MemFsFile = {
            kind: "file",
            contents: base64ToUint8Array(childSnap.contents),
            mtimeMs: childSnap.mtimeMs,
          };
          dir.children.set(name, node);
        }
      }
    } else {
      // childSnap is a dir
      let existing = dir.children.get(name);
      if (existing === undefined || existing.kind === "file") {
        const newDir: MemFsDir = {
          kind: "dir",
          children: new Map(),
          mtimeMs: childSnap.mtimeMs,
        };
        dir.children.set(name, newDir);
        existing = newDir;
      }
      // Recurse into the directory.
      restoreEntry(existing as MemFsDir, childSnap);
    }
  }
}
