// fs host API — createFsHostApi(invoke): JsHostApi, backed by the same
// fs_bridge Tauri commands (and therefore the same Rust-side
// enforce_approval gating) as ExecutionEnvAdapter's readOps/writeOps/etc.
// Path handling mirrors ExecutionEnvAdapter: paths are resolved against
// VIRTUAL_CWD and passed through to fs_bridge as absolute POSIX paths. The
// glob walk reuses findOps's walk shape (relative-match, ENOENT tolerance)
// from execution-env-adapter.ts, with a fixed v1 result limit and no ignore
// patterns (see plan Task 4 — a simpler, javascript-tool-only variant of
// that walk, not a shared abstraction, since findOps also handles `ignore`
// patterns this tool's guest contract doesn't expose).
import type { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { relative as posixRelative, resolve as posixResolve } from "path-browserify";
import { minimatch } from "minimatch";
import { VIRTUAL_CWD } from "../execution-env-adapter";
import type { JsDirEntry, JsHostApi, JsStatResult } from "./types";

type InvokeFn = typeof tauriInvoke;

/** Matches find tool's DEFAULT_LIMIT (pi-coding-agent's find.js) — no ignore patterns in v1. */
const GLOB_RESULT_LIMIT = 1000;

function resolvePath(path: string): string {
  return posixResolve(VIRTUAL_CWD, path);
}

function isNotFoundError(err: unknown): boolean {
  const msg = String(err).toLowerCase();
  return (
    msg.includes("not found") ||
    msg.includes("enoent") ||
    msg.includes("enotdir") ||
    msg.includes("no such file")
  );
}

export function createFsHostApi(invoke: InvokeFn): JsHostApi {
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

    glob: async (pattern, cwd) => {
      const baseDir = resolvePath(cwd ?? VIRTUAL_CWD);
      const results: string[] = [];

      const walk = async (dirPath: string): Promise<void> => {
        if (results.length >= GLOB_RESULT_LIMIT) return;
        let entries: Array<{ name: string; is_dir: boolean }>;
        try {
          entries = await invoke("fs_readdir", { path: dirPath });
        } catch (err) {
          if (isNotFoundError(err)) return;
          throw err;
        }
        for (const entry of entries) {
          if (results.length >= GLOB_RESULT_LIMIT) break;
          const childAbs = dirPath === "/" ? `/${entry.name}` : `${dirPath}/${entry.name}`;
          const rel = posixRelative(baseDir, childAbs);
          if (!entry.is_dir && minimatch(rel, pattern, { dot: true, matchBase: true })) {
            results.push(childAbs);
          }
          if (entry.is_dir) await walk(childAbs);
        }
      };

      await walk(baseDir);
      return results;
    },
  };
}
