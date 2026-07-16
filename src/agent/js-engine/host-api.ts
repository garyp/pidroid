// fs host API — createFsHostApi(invoke): Omit<JsHostApi, "fetch">, backed by the same
// fs_bridge Tauri commands (and therefore the same Rust-side
// enforce_approval gating) as ExecutionEnvAdapter's readOps/writeOps/etc.
// Path handling mirrors ExecutionEnvAdapter: paths are resolved against
// VIRTUAL_CWD and passed through to fs_bridge as absolute POSIX paths. glob
// shares findOps's walkFsTree from execution-env-adapter.ts, with a fixed v1
// result limit and no ignore patterns (this tool's guest contract doesn't
// expose `ignore` — walkFsTree treats that as "no pruning").
import type { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { resolve as posixResolve } from "path-browserify";
import { VIRTUAL_CWD, walkFsTree } from "../execution-env-adapter";
import type { JsDirEntry, JsHostApi, JsStatResult } from "./types";

type InvokeFn = typeof tauriInvoke;

/** Matches find tool's DEFAULT_LIMIT (pi-coding-agent's find.js) — no ignore patterns in v1. */
const GLOB_RESULT_LIMIT = 1000;

function resolvePath(path: string): string {
  return posixResolve(VIRTUAL_CWD, path);
}

export function createFsHostApi(invoke: InvokeFn): Omit<JsHostApi, "fetch"> {
  return {
    readFile: (path) => invoke<string>("fs_read_file", { path: resolvePath(path) }),

    writeFile: async (path, content) => {
      await invoke("fs_write_file", { path: resolvePath(path), content });
    },

    readDir: async (path) => {
      const entries = await invoke<Array<{ name: string; is_dir: boolean }>>("fs_readdir", {
        path: resolvePath(path),
      });
      return entries.map((e): JsDirEntry => ({ name: e.name, isDir: e.is_dir }));
    },

    stat: async (path) => {
      const raw = await invoke<{ is_dir: boolean }>("fs_stat", { path: resolvePath(path) });
      return { isDir: raw.is_dir } satisfies JsStatResult;
    },

    exists: (path) => invoke<boolean>("fs_exists", { path: resolvePath(path) }),

    mkdir: async (path) => {
      await invoke("fs_mkdir", { path: resolvePath(path) });
    },

    glob: (pattern, cwd) =>
      walkFsTree(invoke, { cwd: resolvePath(cwd ?? VIRTUAL_CWD), pattern, limit: GLOB_RESULT_LIMIT }),
  };
}
