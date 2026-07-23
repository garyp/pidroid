// fs host API — createFsHostApi(invoke): the fs.* subset of JsHostApi, backed by the same
// fs_bridge Tauri commands (and therefore the same Rust-side
// enforce_approval gating) as ExecutionEnvAdapter's readOps/writeOps/etc.
// Path handling mirrors ExecutionEnvAdapter: paths are resolved against
// VIRTUAL_CWD and passed through to fs_bridge as absolute POSIX paths. glob
// shares findOps's walkFsTree from execution-env-adapter.ts, with a fixed v1
// result limit and no ignore patterns (this tool's guest contract doesn't
// expose `ignore` — walkFsTree treats that as "no pruning").
//
// readFile/writeFile are byte-only end to end (design § 4.4): fs_read_bytes/
// fs_write_bytes carry raw bytes over the length-prefixed binary envelope
// (src/lib/binary-envelope.ts) rather than JSON strings, so a non-UTF-8 file
// round-trips exactly — all text decode/encode happens guest-side (see
// ./guest/fs.ts).
import type { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { resolve as posixResolve } from "path-browserify";
import { VIRTUAL_CWD, walkFsTree, invokeReaddir } from "../execution-env-adapter";
import { encodeBinaryEnvelope, invokeResultToBytes, wrapBinaryInvokeBody } from "../../lib/binary-envelope";
import type { JsDirEntry, JsHostApi, JsStatResult } from "./types";

type InvokeFn = typeof tauriInvoke;

/** Matches find tool's DEFAULT_LIMIT (pi-coding-agent's find.js) — no ignore patterns in v1. */
const GLOB_RESULT_LIMIT = 1000;

function resolvePath(path: string): string {
  return posixResolve(VIRTUAL_CWD, path);
}

export function createFsHostApi(
  invoke: InvokeFn,
): Omit<JsHostApi, "fetchOpen" | "fetchRead" | "fetchAbort"> {
  return {
    readFile: async (path) =>
      invokeResultToBytes(await invoke("fs_read_bytes", { path: resolvePath(path) })),

    writeFile: async (path, data) => {
      await invoke("fs_write_bytes", wrapBinaryInvokeBody(encodeBinaryEnvelope({ path: resolvePath(path) }, data)));
    },

    readdir: async (path) => {
      const entries = await invoke<Array<{ name: string; is_dir: boolean; is_file: boolean }>>(
        "fs_readdir",
        { path: resolvePath(path) },
      );
      return entries.map((e): JsDirEntry => ({ name: e.name, isDir: e.is_dir, isFile: e.is_file }));
    },

    stat: async (path) => {
      const raw = await invoke<{ is_dir: boolean; is_file: boolean; size: number }>("fs_stat", {
        path: resolvePath(path),
      });
      return { isDir: raw.is_dir, isFile: raw.is_file, size: raw.size } satisfies JsStatResult;
    },

    exists: (path) => invoke<boolean>("fs_exists", { path: resolvePath(path) }),

    mkdir: async (path) => {
      await invoke("fs_mkdir", { path: resolvePath(path) });
    },

    // Layer 3 (js tool) stays on the raw fs_bridge readdir — OPFS-excluded at
    // the Rust boundary, consistent with this tool's other fs.* methods.
    glob: (pattern, cwd) =>
      walkFsTree(invokeReaddir(invoke), { cwd: resolvePath(cwd ?? VIRTUAL_CWD), pattern, limit: GLOB_RESULT_LIMIT }),
  };
}
