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

/**
 * Shared recursive fs_bridge walk-and-match, used by findOps.glob below and
 * by js-engine/host-api.ts's fs.glob. Takes `invokeFn` rather than closing
 * over the module-level `invoke` so both callers (one Tauri-direct, one
 * dependency-injected for testability) can supply their own.
 */
export async function walkFsTree(invokeFn: typeof invoke, opts: WalkFsTreeOptions): Promise<string[]> {
  const { cwd, pattern, limit, ignore = [] } = opts;
  const results: string[] = [];

  const walk = async (dirPath: string): Promise<void> => {
    if (results.length >= limit) return;
    let entries: Array<{ name: string; is_dir: boolean }>;
    try {
      entries = await invokeFn("fs_readdir", { path: tauriPath(dirPath) });
    } catch (err) {
      if (isFsNotFoundError(err)) return;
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
    // glob stays on invoke: read-only fs_readdir over the sandbox mount,
    // unaffected by the OPFS mount split. See Phase-1 plan Task 10.
    glob: (pattern, cwd, options) =>
      walkFsTree(invoke, { cwd, pattern, limit: options.limit, ignore: options.ignore }),
  };
}
