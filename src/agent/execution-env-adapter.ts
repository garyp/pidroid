import { invoke } from "@tauri-apps/api/core";
import { Buffer } from "buffer";
import { relative as posixRelative } from "path-browserify";
import type { LayerDispatcher } from "./mount/layer-dispatcher";
import type {
  ReadOperations,
  EditOperations,
  WriteOperations,
  GrepOperations,
  FindOperations,
  LsOperations,
} from "@earendil-works/pi-coding-agent";
import { minimatch } from "minimatch";

// Virtual working directory. pi-coding-agent resolves relative paths to
// absolute before calling Operations; we pass the absolute path through
// unchanged. The mount registry in fs_bridge.rs requires paths starting with
// "/" and handles sandbox root prepending internally.
export const VIRTUAL_CWD = "/";

function tauriPath(absolutePath: string): string {
  return absolutePath || "/";
}

/**
 * Every fs_bridge caller (findOps here, and js-engine/host-api.ts's fs.*
 * capability) needs to tell "the path doesn't exist" apart from other invoke
 * failures (e.g. NeedsApproval), since only the former should be tolerated
 * mid-walk. fs_bridge's Rust errors aren't a typed enum on this side, so this
 * stays a message-substring check — kept in one place so the two callers
 * can't silently drift on what "not found" means.
 */
export function isFsNotFoundError(err: unknown): boolean {
  const msg = String(err).toLowerCase();
  return (
    msg.includes("not found") ||
    msg.includes("enoent") ||
    msg.includes("enotdir") ||
    msg.includes("no such file")
  );
}

export interface WalkFsTreeOptions {
  cwd: string;
  pattern: string;
  limit: number;
  /** minimatch patterns to prune, relative to `cwd`. Omit for no pruning (js-engine's fs.glob has no ignore concept). */
  ignore?: readonly string[];
}

/** Directory-listing function the walker calls per directory. */
export type WalkReaddir = (path: string) => Promise<ReadonlyArray<{ name: string; is_dir: boolean }>>;

/**
 * Raw fs_bridge readdir. For callers that intentionally walk the Rust-served
 * namespace directly (the composer's `@file` autocomplete, and the QuickJS
 * javascript tool, which is layer-3 and stays OPFS-excluded at the Rust
 * boundary) rather than through the layer-2 dispatcher.
 */
export function invokeReaddir(invokeFn: typeof invoke): WalkReaddir {
  return (path) => invokeFn<Array<{ name: string; is_dir: boolean }>>("fs_readdir", { path });
}

/** A subtree the caller may not read is pruned mid-walk rather than aborting. */
function isWalkPrunableError(err: unknown): boolean {
  return isFsNotFoundError(err) || String(err).toLowerCase().includes("denied by layer-2 policy");
}

/**
 * Shared recursive walk-and-match. Takes a `readdir` function so each caller
 * supplies the access path that matches its layer: `findOps.glob` passes the
 * layer-2 dispatcher's readdir (per-mount policy, same as ls/read/grep), while
 * the js tool and the `@file` autocomplete pass a raw fs_bridge readdir.
 */
export async function walkFsTree(readdir: WalkReaddir, opts: WalkFsTreeOptions): Promise<string[]> {
  const { cwd, pattern, limit, ignore = [] } = opts;
  const results: string[] = [];

  const walk = async (dirPath: string): Promise<void> => {
    if (results.length >= limit) return;
    let entries: ReadonlyArray<{ name: string; is_dir: boolean }>;
    try {
      entries = await readdir(tauriPath(dirPath));
    } catch (err) {
      if (isWalkPrunableError(err)) return;
      throw err;
    }
    for (const entry of entries) {
      if (results.length >= limit) break;
      const childAbs = dirPath === "/" ? `/${entry.name}` : `${dirPath}/${entry.name}`;
      const rel = posixRelative(cwd, childAbs);
      // TODO: ignore patterns don't use matchBase, so `*.test.ts` won't prune
      // nested files — only root-level matches. Fix before wiring findOps in Phase 3.
      if (ignore.some((ig) => minimatch(rel, ig, { dot: true }))) continue;
      if (!entry.is_dir && minimatch(rel, pattern, { dot: true, matchBase: true })) {
        results.push(childAbs);
      }
      if (entry.is_dir) await walk(childAbs);
    }
  };

  await walk(cwd);
  return results;
}

// ---------------------------------------------------------------------------
// Adapter — exposes per-tool Operations interfaces required by
// pi-coding-agent's createCodingTools (readOps, editOps, writeOps, grepOps,
// lsOps, findOps), all backed by the layer-2 LayerDispatcher (per-mount
// policy + write-approval gate), except findOps.glob which stays on invoke
// (see below).
// ---------------------------------------------------------------------------

export class ExecutionEnvAdapter {
  constructor(private readonly dispatcher: LayerDispatcher) {}

  readonly readOps: ReadOperations = {
    readFile: async (absolutePath) => Buffer.from(await this.dispatcher.readFile(tauriPath(absolutePath))),
    access: async (absolutePath) => {
      if (!(await this.dispatcher.exists(tauriPath(absolutePath)))) {
        throw new Error(`ENOENT: no such file or directory: ${absolutePath}`);
      }
    },
  };

  readonly editOps: EditOperations = {
    readFile: async (absolutePath) => Buffer.from(await this.dispatcher.readFile(tauriPath(absolutePath))),
    writeFile: async (absolutePath, content) => {
      await this.dispatcher.writeFile(tauriPath(absolutePath), new TextEncoder().encode(content));
    },
    access: async (absolutePath) => {
      if (!(await this.dispatcher.exists(tauriPath(absolutePath)))) {
        throw new Error(`ENOENT: no such file or directory: ${absolutePath}`);
      }
    },
  };

  readonly writeOps: WriteOperations = {
    writeFile: async (absolutePath, content) => {
      await this.dispatcher.writeFile(tauriPath(absolutePath), new TextEncoder().encode(content));
    },
    mkdir: async (absolutePath) => {
      await this.dispatcher.mkdir(tauriPath(absolutePath));
    },
  };

  readonly grepOps: GrepOperations = {
    isDirectory: async (absolutePath) => (await this.dispatcher.stat(tauriPath(absolutePath))).is_dir,
    readFile: async (absolutePath): Promise<string> =>
      new TextDecoder().decode(await this.dispatcher.readFile(tauriPath(absolutePath))),
  };

  readonly lsOps: LsOperations = {
    exists: (absolutePath) => this.dispatcher.exists(tauriPath(absolutePath)),
    stat: async (absolutePath) => {
      const raw = await this.dispatcher.stat(tauriPath(absolutePath));
      return { isDirectory: () => raw.is_dir };
    },
    readdir: async (absolutePath) => (await this.dispatcher.readdir(tauriPath(absolutePath))).map((e) => e.name),
  };

  readonly findOps: FindOperations = {
    exists: (absolutePath) => this.dispatcher.exists(tauriPath(absolutePath)),
    // glob walks via the layer-2 dispatcher, exactly like readOps/lsOps/grepOps,
    // so it honors per-mount policy and can traverse any mount the agent may
    // read (not just the sandbox). Denied subtrees are pruned mid-walk.
    glob: (pattern, cwd, options) =>
      walkFsTree((p) => this.dispatcher.readdir(p), { cwd, pattern, limit: options.limit, ignore: options.ignore }),
  };
}
