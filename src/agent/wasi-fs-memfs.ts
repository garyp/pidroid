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
  // Internal access (for tests and FdTable)
  // -------------------------------------------------------------------------

  /** Return the raw root dir node (used by FdTable for direct manipulation). */
  get root(): MemFsDir {
    return this._root;
  }
}
