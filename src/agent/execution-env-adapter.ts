import { invoke } from "@tauri-apps/api/core";
import { Buffer } from "buffer";
import { relative as posixRelative } from "path-browserify";
import type {
  ReadOperations,
  EditOperations,
  WriteOperations,
  GrepOperations,
  FindOperations,
  LsOperations,
  BashOperations,
} from "@earendil-works/pi-coding-agent";
import { minimatch } from "minimatch";

// Virtual working directory. pi-coding-agent resolves relative paths to
// absolute before calling Operations; we strip the leading "/" before
// passing to Tauri (fs_bridge prepends the real sandbox root).
export const VIRTUAL_CWD = "/";

function tauriPath(absolutePath: string): string {
  return absolutePath.replace(/^\/+/, "") || ".";
}

// ---------------------------------------------------------------------------
// Adapter — exposes per-tool Operations interfaces required by
// pi-coding-agent's createCodingTools (readOps, editOps, writeOps, grepOps,
// lsOps, findOps, bashOps), all backed by Tauri fs_bridge IPC commands.
// ---------------------------------------------------------------------------

export class ExecutionEnvAdapter {
  readonly readOps: ReadOperations = {
    readFile: async (absolutePath) => {
      const content: string = await invoke("fs_read_file", { path: tauriPath(absolutePath) });
      return Buffer.from(content);
    },
    access: async (absolutePath) => {
      const exists: boolean = await invoke("fs_exists", { path: tauriPath(absolutePath) });
      if (!exists) throw new Error(`ENOENT: no such file or directory: ${absolutePath}`);
    },
  };

  readonly editOps: EditOperations = {
    readFile: async (absolutePath) => {
      const content: string = await invoke("fs_read_file", { path: tauriPath(absolutePath) });
      return Buffer.from(content);
    },
    writeFile: async (absolutePath, content) => {
      await invoke("fs_write_file", { path: tauriPath(absolutePath), content });
    },
    access: async (absolutePath) => {
      const exists: boolean = await invoke("fs_exists", { path: tauriPath(absolutePath) });
      if (!exists) throw new Error(`ENOENT: no such file or directory: ${absolutePath}`);
    },
  };

  readonly writeOps: WriteOperations = {
    writeFile: async (absolutePath, content) => {
      await invoke("fs_write_file", { path: tauriPath(absolutePath), content });
    },
    mkdir: async (absolutePath) => {
      await invoke("fs_mkdir", { path: tauriPath(absolutePath) });
    },
  };

  readonly grepOps: GrepOperations = {
    isDirectory: async (absolutePath) => {
      const raw: { is_dir: boolean } = await invoke("fs_stat", { path: tauriPath(absolutePath) });
      return raw.is_dir;
    },
    readFile: async (absolutePath): Promise<string> => {
      return invoke("fs_read_file", { path: tauriPath(absolutePath) });
    },
  };

  readonly lsOps: LsOperations = {
    exists: (absolutePath) => invoke("fs_exists", { path: tauriPath(absolutePath) }),
    stat: async (absolutePath) => {
      const raw: { is_dir: boolean } = await invoke("fs_stat", { path: tauriPath(absolutePath) });
      return { isDirectory: () => raw.is_dir };
    },
    readdir: async (absolutePath) => {
      const entries: Array<{ name: string }> = await invoke("fs_readdir", {
        path: tauriPath(absolutePath),
      });
      return entries.map((e) => e.name);
    },
  };

  readonly findOps: FindOperations = {
    exists: (absolutePath) => invoke("fs_exists", { path: tauriPath(absolutePath) }),
    glob: async (pattern, cwd, options) => {
      const { ignore, limit } = options;
      const results: string[] = [];

      const walk = async (dirPath: string): Promise<void> => {
        if (results.length >= limit) return;
        let entries: Array<{ name: string; is_dir: boolean }>;
        try {
          entries = await invoke("fs_readdir", { path: tauriPath(dirPath) });
        } catch (err) {
          const msg = String(err).toLowerCase();
          if (
            msg.includes("not found") ||
            msg.includes("enoent") ||
            msg.includes("enotdir") ||
            msg.includes("no such file")
          ) {
            return;
          }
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
    },
  };

  // bash is deferred to Phase 3 (ToolPool + WASM wash). Stub so pi-coding-agent
  // can include the bash tool definition; it returns a clear error if invoked.
  readonly bashOps: BashOperations = {
    exec: async (_command, _cwd, options) => {
      const msg = Buffer.from("bash tool not available in Phase 2 (requires WASM ToolPool)");
      options.onData(msg);
      return { exitCode: 1 };
    },
  };
}
