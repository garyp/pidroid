// src/agent/fs-drivers/opfs.ts
//
// OpfsDriver — JS sync driver backed by the OPFS-backed filesystem in
// src/stubs/node-fs.ts.  Constructed at worker boot with the mount prefix
// it is responsible for (e.g. "/home/user/.pi").
//
// Task 3.1 (Plan B): driver is a thin path-prepending wrapper around the
// existing node-fs.ts exports.  All OPFS state (sync-handle pool, shadow
// tree, deferred-write buffer) continues to live in node-fs.ts +
// opfs-fs-root.ts so this extraction has zero risk of changing layer-1
// behavior.
//
// Task 3.2 will invert the relationship: node-fs.ts becomes a thin layer-1
// dispatcher that consults the mount snapshot and calls
// OpfsDriver.readFileSync (etc.) for paths under the OPFS mount.  At that
// point OpfsDriver will own the OPFS state directly.
//
// The class implements the standard `JsFsDriverSync` interface (7 methods)
// AND exposes OPFS-specific extras (appendFileSync, rmSync, realpathSync,
// openSync/readSync/closeSync) used by pi-coding-agent's SessionManager
// and by src/stubs/node-fs-promises.ts.  TS structural typing means the
// same class satisfies `JsFsDriverSync` while also carrying additional
// public methods.

import type { JsFsDriverSync } from "../mount/js-driver";
import type { Capabilities, DirEntry, FileStats, FsCallContext } from "../mount/types";

import {
  readFileSync as nfReadFileSync,
  writeFileSync as nfWriteFileSync,
  appendFileSync as nfAppendFileSync,
  existsSync as nfExistsSync,
  statSync as nfStatSync,
  readdirSync as nfReaddirSync,
  mkdirSync as nfMkdirSync,
  unlinkSync as nfUnlinkSync,
  rmSync as nfRmSync,
  realpathSync as nfRealpathSync,
  openSync as nfOpenSync,
  readSync as nfReadSync,
  closeSync as nfCloseSync,
  type StatResult,
} from "../../stubs/node-fs";

/**
 * Join the driver's mount prefix with a rel-path.  Both inputs are normalized:
 * `basePrefix` always starts with "/" and never has a trailing slash (except
 * for root "/"); `rel` is empty or has no leading slash.
 */
function joinRel(basePrefix: string, rel: string): string {
  if (basePrefix === "/") return rel === "" ? "/" : `/${rel}`;
  if (rel === "") return basePrefix;
  return `${basePrefix}/${rel}`;
}

/**
 * Adapt the legacy `StatResult` shape (with isFile()/isDirectory() methods)
 * to the mount-typed `FileStats` shape (plain booleans + optional mtime).
 */
function statResultToFileStats(s: StatResult): FileStats {
  return {
    is_file: s.isFile(),
    is_dir: s.isDirectory(),
    size: s.size,
    modified_ms: typeof s.mtimeMs === "number" ? s.mtimeMs : null,
  };
}

export class OpfsDriver implements JsFsDriverSync {
  readonly kind = "js:opfs";
  readonly capabilities: Capabilities = { readable: true, writable: true };

  private readonly mountPrefix: string;

  constructor(mountPrefix: string) {
    if (!mountPrefix.startsWith("/")) {
      throw new Error(`OpfsDriver: mountPrefix must be absolute (got: ${mountPrefix})`);
    }
    // Strip trailing slashes (except for the root mount "/").
    const trimmed = mountPrefix.replace(/\/+$/, "");
    this.mountPrefix = trimmed === "" ? "/" : trimmed;
  }

  // ----- JsFsDriverSync (7 standard methods) -----

  readFileSync(rel: string, _ctx: FsCallContext): Uint8Array {
    // node-fs.ts readFileSync returns Buffer (a Uint8Array subclass) when no
    // encoding is supplied — pass through directly.
    const content = nfReadFileSync(joinRel(this.mountPrefix, rel));
    if (typeof content === "string") {
      // Defensive: node-fs.ts only returns a string when an encoding option
      // is supplied; we never supply one above.  Encode in case the contract
      // ever changes.
      return new TextEncoder().encode(content);
    }
    return content;
  }

  writeFileSync(rel: string, content: Uint8Array, _ctx: FsCallContext): void {
    nfWriteFileSync(joinRel(this.mountPrefix, rel), content);
  }

  existsSync(rel: string, _ctx: FsCallContext): boolean {
    return nfExistsSync(joinRel(this.mountPrefix, rel));
  }

  statSync(rel: string, _ctx: FsCallContext): FileStats {
    return statResultToFileStats(nfStatSync(joinRel(this.mountPrefix, rel)));
  }

  readdirSync(rel: string, _ctx: FsCallContext): DirEntry[] {
    // node-fs.ts readdirSync returns string[] — to satisfy the DirEntry[]
    // contract we stat each child.  This is cheap because statSync is a pure
    // shadow-tree lookup.
    const parentPath = joinRel(this.mountPrefix, rel);
    const names = nfReaddirSync(parentPath);
    const parentNorm = parentPath === "/" ? "" : parentPath;
    return names.map((name) => {
      const childPath = `${parentNorm}/${name}`;
      try {
        const s = nfStatSync(childPath);
        return {
          name,
          is_file: s.isFile(),
          is_dir: s.isDirectory(),
          size: s.size,
        };
      } catch {
        // Defensive: if a child disappeared between readdir and stat, surface
        // it as an empty file entry rather than failing the whole listing.
        return { name, is_file: true, is_dir: false, size: 0 };
      }
    });
  }

  mkdirSync(rel: string, _ctx: FsCallContext): void {
    // Layer-2/3 contract: mkdirSync creates the directory and any missing
    // parents (matches the Operations interface expected behavior).  Pass
    // `recursive: true` so callers don't need to also mkdirSync the parent.
    nfMkdirSync(joinRel(this.mountPrefix, rel), { recursive: true });
  }

  unlinkSync(rel: string, _ctx: FsCallContext): void {
    nfUnlinkSync(joinRel(this.mountPrefix, rel));
  }

  // ----- OPFS-specific extras (not part of JsFsDriverSync) -----

  /**
   * Append `content` to the file at `rel`.  Used by SessionManager's append-only
   * JSONL writes.  Buffers if the OPFS handle isn't yet primed.
   */
  appendFileSync(rel: string, content: Uint8Array | string): void {
    nfAppendFileSync(joinRel(this.mountPrefix, rel), content);
  }

  /**
   * Remove a file or (with `recursive: true`) a directory subtree.
   */
  rmSync(rel: string, opts?: { recursive?: boolean; force?: boolean }): void {
    nfRmSync(joinRel(this.mountPrefix, rel), opts);
  }

  /**
   * Identity realpath for OPFS (no symlinks); echoes the joined absolute path.
   * Named `realpathSyncOf` to avoid colliding with the legacy `realpathSync`
   * export's call-shape (which also exposes a `.native` member).
   */
  realpathSyncOf(rel: string): string {
    return nfRealpathSync(joinRel(this.mountPrefix, rel));
  }

  /** Allocate an fd referencing `rel`; pair with `readSync` / `closeSync`. */
  openSync(rel: string, flags: string | number, mode?: number): number {
    return nfOpenSync(joinRel(this.mountPrefix, rel), flags, mode);
  }

  /** Read into `buffer` at `offset` for `length` bytes from `position`. */
  readSync(
    fd: number,
    buffer: Uint8Array,
    offset: number,
    length: number,
    position: number | null,
  ): number {
    return nfReadSync(fd, buffer, offset, length, position);
  }

  /** Release the fd allocated by openSync. */
  closeSync(fd: number): void {
    nfCloseSync(fd);
  }
}
