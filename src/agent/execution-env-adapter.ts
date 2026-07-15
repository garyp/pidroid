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
import type { BashToolEnv } from "./bash-tool-env";
import type { ToolPool } from "./tool-pool";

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
// lsOps, findOps, bashOps), all backed by Tauri fs_bridge IPC commands.
// ---------------------------------------------------------------------------

export class ExecutionEnvAdapter {
  private readonly bashToolEnv: BashToolEnv;
  private readonly toolPool: ToolPool;

  constructor(bashToolEnv: BashToolEnv, toolPool: ToolPool) {
    this.bashToolEnv = bashToolEnv;
    this.toolPool = toolPool;
  }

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
    glob: (pattern, cwd, options) =>
      walkFsTree(invoke, { cwd, pattern, limit: options.limit, ignore: options.ignore }),
  };

  // Phase 3b: bash routes through ToolPool → WASM via JSPI.
  //
  // All commands are routed through wash.wasm via `wash -c <command>`. JS must
  // not reimplement shell parsing; wash is the shell. coreutils.wasm remains
  // bundled so that when wash gains subprocess-spawning support (Phase 3c) it
  // can dispatch to coreutils itself without a new build.
  //
  // exec signature from @earendil-works/pi-coding-agent/dist/core/tools/bash.d.ts:
  //   exec(command, cwd, { onData, signal?, timeout?, env? }) → Promise<{ exitCode }>
  readonly bashOps: BashOperations = {
    exec: async (command, cwd, options) => {
      if (this.bashToolEnv.degraded) {
        throw new Error(
          "bash unavailable: JSPI not supported in this WebView (Chromium 137+ required)",
        );
      }
      // Lazily compile WASM modules on first bash use. Idempotent: subsequent
      // calls resolve immediately. The degraded check above short-circuits
      // before this, so init never runs when JSPI is unavailable.
      await this.bashToolEnv.ensureInitialized();
      const washModule = this.bashToolEnv.getModule("wash.wasm");
      if (!washModule) {
        throw new Error(
          "bash unavailable: wash.wasm not bundled (see scripts/wasm/README.md)",
        );
      }

      // Start with a sensible default PATH so wash can locate coreutils binaries.
      // The coreutils-root preopen provides /bin and /usr/bin entries in the WASI
      // shim's fd table; wash needs PATH to know which directories to search.
      // Caller-supplied env takes precedence via the merge below.
      const envRecord: Record<string, string> = {
        PATH: "/usr/bin:/bin:/usr/local/bin",
      };
      if (options.env) {
        for (const [k, v] of Object.entries(options.env)) {
          if (v !== undefined) envRecord[k] = v;
        }
      }

      // Collect available child modules for subprocess spawning (T5).
      // Only pass modules that were successfully loaded — getModule returns
      // undefined for modules that failed to load at boot.
      // wash.wasm is included so that `sh /tmp/script.sh` works: the spawn
      // handler resolves "sh"/"bash" to wash.wasm (see coreutils-dispatch.ts).
      const childModules: Record<string, WebAssembly.Module> = {};
      for (const name of ["coreutils.wasm", "findutils.wasm", "diffutils.wasm", "ripgrep.wasm", "wash.wasm"]) {
        const mod = this.bashToolEnv.getModule(name);
        if (mod !== undefined) childModules[name] = mod;
      }

      const { runId, result } = await this.toolPool.run({
        module: washModule,
        args: ["wash", "-c", command],
        env: envRecord,
        stdin: new Uint8Array(),
        cwd: cwd ?? "/",
        preopens: { "/tmp": "memfs", "/": "tauri" },
        childModules,
      });

      // Wire abort signal so the UI/agent can cancel a running command.
      options.signal?.addEventListener("abort", () => {
        this.toolPool.abort(runId);
      }, { once: true });

      const final = await result;

      // Feed combined stdout+stderr to onData so pi-coding-agent can stream
      // output to the UI. We emit one chunk for each of stdout and stderr.
      if (final.stdout.byteLength > 0) {
        options.onData(Buffer.from(final.stdout) as Buffer);
      }
      if (final.stderr.byteLength > 0) {
        options.onData(Buffer.from(final.stderr) as Buffer);
      }

      return { exitCode: final.exitCode };
    },
  };
}
