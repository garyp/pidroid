// fs host API — createFsHostApi(fs): the fs.* subset of JsHostApi.
//
// The QuickJS `javascript` tool is invoked by the agent and runs at the same
// trust level as the agent's own file tools, so it is given the SAME file
// access: its fs.* is backed by the layer-2 LayerDispatcher (per-mount policy,
// write-approval gate, synthetic-parent overlay) — identical to
// ExecutionEnvAdapter's readOps/writeOps/etc. This supersedes the earlier
// "js tool is OPFS-excluded" posture; the QuickJS engine remains a real
// isolation primitive (the guest gets only host-injected capabilities), and a
// future extension-in-QuickJS context can inject a narrower fs. See
// docs/superpowers/decisions/2026-07-23-js-tool-layer2-fs-access.md.
//
// Path handling mirrors ExecutionEnvAdapter: paths are resolved against
// VIRTUAL_CWD and passed through as absolute POSIX paths. readFile/writeFile are
// byte-only end to end (Uint8Array in/out); the dispatcher handles the binary
// envelope and Android IPC wrapping, so a non-UTF-8 file round-trips exactly —
// all text decode/encode happens guest-side (see ./guest/fs.ts). glob shares
// findOps's walkFsTree, driven by the dispatcher's readdir with a fixed v1
// result limit and no ignore patterns (this tool's guest contract doesn't
// expose `ignore` — walkFsTree treats that as "no pruning").
import { resolve as posixResolve } from "path-browserify";
import { VIRTUAL_CWD, walkFsTree } from "../execution-env-adapter";
import type { JsDirEntry, JsHostApi, JsStatResult } from "./types";

/**
 * The subset of the layer-2 LayerDispatcher the js tool's fs.* needs. Passing
 * the dispatcher (rather than a raw `invoke`) is what gives the js tool the same
 * per-mount access as the agent's file tools.
 */
export interface HostFsBackend {
  readFile(path: string): Promise<Uint8Array>;
  writeFile(path: string, content: Uint8Array): Promise<void>;
  readdir(path: string): Promise<ReadonlyArray<{ name: string; is_dir: boolean; is_file: boolean }>>;
  stat(path: string): Promise<{ is_dir: boolean; is_file: boolean; size: number }>;
  exists(path: string): Promise<boolean>;
  mkdir(path: string): Promise<void>;
}

/** Matches find tool's DEFAULT_LIMIT (pi-coding-agent's find.js) — no ignore patterns in v1. */
const GLOB_RESULT_LIMIT = 1000;

function resolvePath(path: string): string {
  return posixResolve(VIRTUAL_CWD, path);
}

export function createFsHostApi(
  fs: HostFsBackend,
): Omit<JsHostApi, "fetchOpen" | "fetchRead" | "fetchAbort"> {
  return {
    readFile: (path) => fs.readFile(resolvePath(path)),

    writeFile: (path, data) => fs.writeFile(resolvePath(path), data),

    readdir: async (path) =>
      (await fs.readdir(resolvePath(path))).map(
        (e): JsDirEntry => ({ name: e.name, isDir: e.is_dir, isFile: e.is_file }),
      ),

    stat: async (path) => {
      const s = await fs.stat(resolvePath(path));
      return { isDir: s.is_dir, isFile: s.is_file, size: s.size } satisfies JsStatResult;
    },

    exists: (path) => fs.exists(resolvePath(path)),

    mkdir: async (path) => {
      await fs.mkdir(resolvePath(path));
    },

    glob: (pattern, cwd) =>
      walkFsTree((p) => fs.readdir(p), { cwd: resolvePath(cwd ?? VIRTUAL_CWD), pattern, limit: GLOB_RESULT_LIMIT }),
  };
}
